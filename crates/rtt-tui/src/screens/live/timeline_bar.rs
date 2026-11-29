//! Bottom Live timeline bar caching, marker rendering, and hover/click popover
//! (`timeline-plan` section 3 T-1..T-6, `annot-plan` section 4 H-1..H-5).

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use rtt_core::{Annotation, Keynote, KeynoteKind, Timestamp};
use time::UtcOffset;

use crate::hit::HitTarget;
use crate::key_config::RebindableAction;
use crate::keymap::{BindingId, KeyContext};
use crate::screens::live::keys::LiveBinding;
use crate::screens::live::RowMeta;
use crate::state::{ActiveTab, TuiState};
use crate::timeline::{
    fill_timeline_markers, format_timeline_annotation, format_timeline_range,
    format_timeline_start, MarkerKind, TimelineAnnotation, TimelineScale,
    TIMELINE_POPOVER_MAX_ITEMS,
};
use crate::wrap::{display_width, truncate_to_width};

const MIN_TRACK_FOR_FULL_HINT: usize = 8;
const MIN_TRACK_FOR_COMPACT_HINT: usize = 4;
const POPOVER_MAX_WIDTH: usize = 60;
const POPOVER_MIN_WIDTH: usize = 12;

/// Active left-button press/drag state on the bottom timeline bar (T-5, T-6, H-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimelineDragState {
    /// Column where the left button was pressed.
    pub(crate) anchor_x: u16,
    /// Most recent pointer column during the drag.
    pub(crate) current_x: u16,
    /// `true` once the pointer moved horizontally away from `anchor_x`.
    pub(crate) moved: bool,
    /// `true` when the initial press landed on a [`HitTarget::TimelineMarker`] cell (H-4).
    pub(crate) on_marker: bool,
}

/// Active timeline annotation popover state (`annot-plan` H-3, H-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimelinePopover {
    /// Zero-based track column anchored by hover or click (`0..track_w`).
    pub(crate) col: usize,
    /// `true` when pinned open by clicking a marker (H-4); `false` when hover-opened (H-3).
    pub(crate) pinned: bool,
}

/// Geometry of the most recently rendered timeline bar used for click/drag/hover hit mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimelineBarLayout {
    pub(crate) bar: Rect,
    pub(crate) track_x: u16,
    pub(crate) track_w: u16,
    pub(crate) now_x: u16,
}

impl TimelineBarLayout {
    /// Converts a screen column `x` into a clamped zero-based track cell index (`0..track_w`).
    #[must_use]
    pub(crate) fn screen_x_to_col(self, x: u16) -> usize {
        if self.track_w == 0 {
            return 0;
        }
        usize::from(x.saturating_sub(self.track_x)).min(usize::from(self.track_w - 1))
    }
}

/// Frame-reused cache for [`TimelineScale`], labels, and projected annotation markers so
/// steady-state frames perform zero heap allocations (`timeline-plan` 5, `annot-plan` 6).
#[derive(Debug, Default)]
pub(crate) struct TimelineCache {
    rows_version: u64,
    annot_version: u64,
    track_w: usize,
    offset_secs: i32,
    valid: bool,
    annot_valid: bool,
    timestamps: Vec<Timestamp>,
    scale: Option<TimelineScale>,
    start_label: String,
    start_label_w: usize,
    hint_key: Option<(Timestamp, Timestamp, Timestamp, i32)>,
    hint_range_text: String,
    annotations: Vec<TimelineAnnotation>,
    markers: Vec<Option<MarkerKind>>,
}

impl TimelineCache {
    pub(crate) fn ensure_start_label(
        &mut self,
        rows_version: u64,
        row_meta: &[RowMeta],
        offset: UtcOffset,
    ) -> (&str, usize) {
        let offset_secs = offset.whole_seconds();
        if !self.valid || self.rows_version != rows_version || self.offset_secs != offset_secs {
            if let (Some(first), Some(last)) = (row_meta.first(), row_meta.last()) {
                self.start_label = format_timeline_start(first.at, last.at, offset);
                self.start_label_w = display_width(&self.start_label);
            } else {
                self.start_label.clear();
                self.start_label_w = 0;
            }
            self.rows_version = rows_version;
            self.offset_secs = offset_secs;
            self.valid = false;
            self.annot_valid = false;
        }
        (&self.start_label, self.start_label_w)
    }

    pub(crate) fn ensure_scale(
        &mut self,
        rows_version: u64,
        track_w: usize,
        row_meta: &[RowMeta],
        offset: UtcOffset,
    ) -> Option<&TimelineScale> {
        let offset_secs = offset.whole_seconds();
        if !self.valid
            || self.rows_version != rows_version
            || self.track_w != track_w
            || self.offset_secs != offset_secs
        {
            self.timestamps.clear();
            self.timestamps.extend(row_meta.iter().map(|m| m.at));
            self.scale = TimelineScale::build(&self.timestamps, track_w);
            if let (Some(first), Some(last)) = (row_meta.first(), row_meta.last()) {
                self.start_label = format_timeline_start(first.at, last.at, offset);
                self.start_label_w = display_width(&self.start_label);
            } else {
                self.start_label.clear();
                self.start_label_w = 0;
            }
            self.rows_version = rows_version;
            self.track_w = track_w;
            self.offset_secs = offset_secs;
            self.valid = true;
            self.annot_valid = false;
        }
        self.scale.as_ref()
    }

    pub(crate) fn ensure_markers(
        &mut self,
        annot_version: u64,
        loaded: &[Annotation],
        current_keynotes: &[Keynote],
        previous_keynotes: Option<&[Keynote]>,
    ) {
        if self.annot_valid && self.annot_version == annot_version {
            return;
        }
        self.annotations.clear();
        let Some(scale) = self.scale.as_ref() else {
            self.markers.clear();
            self.annot_version = annot_version;
            self.annot_valid = true;
            return;
        };
        let first = scale.first_time();
        let last = scale.last_time();
        let track_w = scale.track_width();

        let mut push_unique =
            |at: Timestamp, kind: KeynoteKind, text: &str| {
                if at < first || at > last || text.is_empty() {
                    return;
                }
                if self.annotations.iter().any(|existing| {
                    existing.at == at && existing.kind == kind && existing.text == text
                }) {
                    return;
                }
                let col = scale.time_to_cell(at);
                self.annotations.push(TimelineAnnotation {
                    at,
                    kind,
                    text: text.to_string(),
                    col,
                });
            };

        for a in loaded {
            push_unique(a.at, a.kind, &a.text);
        }
        for k in current_keynotes {
            push_unique(k.at, k.kind, &k.text);
        }
        if let Some(prev) = previous_keynotes {
            for k in prev {
                push_unique(k.at, k.kind, &k.text);
            }
        }

        self.annotations.sort_by(|a, b| {
            a.at.cmp(&b.at)
                .then_with(|| kind_order(a.kind).cmp(&kind_order(b.kind)))
                .then_with(|| a.text.cmp(&b.text))
        });

        fill_timeline_markers(&self.annotations, track_w, &mut self.markers);
        self.annot_version = annot_version;
        self.annot_valid = true;
    }

    pub(crate) fn range_label(
        &mut self,
        from: Timestamp,
        to: Timestamp,
        latest: Timestamp,
        offset: UtcOffset,
    ) -> &str {
        let key = (from, to, latest, offset.whole_seconds());
        if self.hint_key != Some(key) {
            self.hint_range_text = format_timeline_range(from, to, latest, offset);
            self.hint_key = Some(key);
        }
        &self.hint_range_text
    }

    pub(crate) fn scale(&self) -> Option<&TimelineScale> {
        self.scale.as_ref()
    }

    pub(crate) fn markers(&self) -> &[Option<MarkerKind>] {
        &self.markers
    }

    pub(crate) fn has_items_near_col(&self, col: usize) -> bool {
        let lo = col.saturating_sub(1);
        let hi = col.saturating_add(1);
        self.annotations
            .iter()
            .any(|item| item.col >= lo && item.col <= hi)
    }

    pub(crate) fn items_near_col(&self, col: usize) -> impl Iterator<Item = &TimelineAnnotation> {
        let lo = col.saturating_sub(1);
        let hi = col.saturating_add(1);
        self.annotations
            .iter()
            .filter(move |item| item.col >= lo && item.col <= hi)
            .take(TIMELINE_POPOVER_MAX_ITEMS)
    }
}

const fn kind_order(kind: KeynoteKind) -> u8 {
    match kind {
        KeynoteKind::Pinned => 0,
        KeynoteKind::Memo => 1,
        KeynoteKind::Auto => 2,
    }
}

#[derive(Clone, Copy)]
enum RightHintMode {
    None,
    Compact,
    Full,
}

/// Renders the 1-row bottom Live timeline bar into `buf` and registers [`HitTarget::Timeline`]
/// and [`HitTarget::TimelineMarker`] (`timeline-plan` T-1..T-6, `annot-plan` H-2).
pub(crate) fn render_timeline_bar(bar: Rect, state: &mut TuiState, buf: &mut Buffer) {
    if bar.width == 0 || bar.height == 0 {
        state.live.timeline_bar_layout = None;
        return;
    }

    state.hit_map_mut().push(bar, HitTarget::Timeline);

    let theme = state.theme();
    let muted = theme.muted();
    let inner_x = bar.x.saturating_add(1);
    let inner_w = usize::from(bar.width.saturating_sub(2));
    if inner_w == 0 || state.live.row_meta.is_empty() {
        state.live.timeline_bar_layout = None;
        draw_plain_rule(inner_x, bar.y, inner_w, muted, buf);
        return;
    }

    let rows_version = state.live.rows_version;
    let offset = state.local_offset();
    let last_ts = state.live.row_meta[state.live.row_meta.len() - 1].at;
    let (_, start_w) =
        state
            .live
            .timeline_cache
            .ensure_start_label(rows_version, &state.live.row_meta, offset);

    let key_label = state
        .keymap()
        .active_key_label(RebindableAction::RangeSummary);
    let dragging_active = state.live.timeline_drag.is_some_and(|d| d.moved);
    let finalized_range = if dragging_active {
        None
    } else {
        state.live.timeline_range
    };

    let left_prefix_w = start_w.saturating_add(1);
    let now_w = 3usize;
    let (hint_mode, right_w) = compute_right_hint_mode(
        inner_w,
        left_prefix_w,
        key_label,
        finalized_range,
        last_ts,
        offset,
        &mut state.live.timeline_cache,
    );

    if inner_w <= left_prefix_w + right_w {
        state.live.timeline_bar_layout = None;
        draw_plain_rule(inner_x, bar.y, inner_w, muted, buf);
        return;
    }

    let track_w = inner_w - left_prefix_w - right_w;
    let track_x = inner_x.saturating_add(left_prefix_w as u16);
    let right_x = track_x.saturating_add(track_w as u16);
    let now_x = inner_x.saturating_add((inner_w - now_w) as u16);

    let bar_layout = TimelineBarLayout {
        bar,
        track_x,
        track_w: track_w as u16,
        now_x,
    };
    state.live.timeline_bar_layout = Some(bar_layout);

    let vis_times = visible_translation_time_range(state);
    let drag_state = state.live.timeline_drag;
    if state
        .live
        .timeline_cache
        .ensure_scale(rows_version, track_w, &state.live.row_meta, offset)
        .is_none()
    {
        return;
    }

    let prev_keynotes = if state.is_showing_previous_note() {
        state
            .live
            .previous_note
            .as_ref()
            .map(|v| v.keynotes.as_slice())
    } else {
        None
    };
    state.live.timeline_cache.ensure_markers(
        state.live.annot_version,
        &state.live.loaded_annotations,
        &state.live.notes_view.keynotes,
        prev_keynotes,
    );

    let start_label = state.live.timeline_cache.start_label.as_str();
    buf.set_stringn(inner_x, bar.y, start_label, start_w, muted);

    render_timeline_track(
        bar_layout,
        vis_times,
        drag_state,
        finalized_range,
        state,
        buf,
    );

    render_timeline_right_side(bar_layout, right_x, hint_mode, key_label, state, buf);
}

fn draw_plain_rule(x: u16, y: u16, width: usize, style: ratatui::style::Style, buf: &mut Buffer) {
    for dx in 0..width {
        buf.set_stringn(x.saturating_add(dx as u16), y, "─", 1, style);
    }
}

fn compute_right_hint_mode(
    inner_w: usize,
    left_prefix_w: usize,
    key_label: &str,
    finalized_range: Option<(Timestamp, Timestamp)>,
    last_ts: Timestamp,
    offset: UtcOffset,
    cache: &mut TimelineCache,
) -> (RightHintMode, usize) {
    let now_w = 3usize;
    let plain_right_w = 1 + now_w;
    let Some((from, to)) = finalized_range else {
        return (RightHintMode::None, plain_right_w);
    };
    let key_w = display_width(key_label);
    let range_text_w = display_width(cache.range_label(from, to, last_ts, offset));
    let full_w =
        1 + key_w + display_width(" Summarize ") + range_text_w + display_width(" · Esc  ") + now_w;
    let compact_w = 1 + key_w + display_width(" Summarize  ") + now_w;
    if inner_w >= left_prefix_w + MIN_TRACK_FOR_FULL_HINT + full_w {
        (RightHintMode::Full, full_w)
    } else if inner_w >= left_prefix_w + MIN_TRACK_FOR_COMPACT_HINT + compact_w {
        (RightHintMode::Compact, compact_w)
    } else {
        (RightHintMode::None, plain_right_w)
    }
}

fn render_timeline_track(
    layout: TimelineBarLayout,
    vis_times: Option<(Timestamp, Timestamp)>,
    drag_state: Option<TimelineDragState>,
    finalized_range: Option<(Timestamp, Timestamp)>,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let track_w = usize::from(layout.track_w);
    let theme = state.theme();
    let muted = theme.muted();
    let rule = theme.rule();
    let selected_style = theme.selected();

    let Some(scale) = state.live.timeline_cache.scale() else {
        return;
    };
    let vis_cols = vis_times.map(|(v0, v1)| (scale.time_to_cell(v0), scale.time_to_cell(v1)));
    let sel_cols = if let Some(drag) = drag_state.filter(|d| d.moved) {
        let a = layout.screen_x_to_col(drag.anchor_x);
        let b = layout.screen_x_to_col(drag.current_x);
        Some((a.min(b), a.max(b)))
    } else if let Some((r0, r1)) = finalized_range {
        let a = scale.time_to_cell(r0);
        let b = scale.time_to_cell(r1);
        Some((a.min(b), a.max(b)))
    } else {
        None
    };

    let y = layout.bar.y;
    for col in 0..track_w {
        let x = layout.track_x.saturating_add(col as u16);
        let marker = state
            .live
            .timeline_cache
            .markers()
            .get(col)
            .copied()
            .flatten();
        let (glyph, base_style) = if let Some(mk) = marker {
            (mk.symbol(), muted)
        } else if scale.is_gap_col(col) {
            ("┊", muted)
        } else if vis_cols.is_some_and(|(v0, v1)| col >= v0 && col <= v1) {
            ("━", rule)
        } else {
            ("─", muted)
        };
        buf.set_stringn(x, y, glyph, 1, base_style);
        if sel_cols.is_some_and(|(s0, s1)| col >= s0 && col <= s1) {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(selected_style);
            }
        }
        if marker.is_some() {
            state
                .hit_map
                .push(Rect::new(x, y, 1, 1), HitTarget::TimelineMarker);
        }
    }
}

fn render_timeline_right_side(
    layout: TimelineBarLayout,
    right_x: u16,
    hint_mode: RightHintMode,
    key_label: &str,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let y = layout.bar.y;
    let now_x = layout.now_x;
    let key_w = display_width(key_label);
    let theme = state.theme();
    let body = theme.body();
    let muted = theme.muted();

    match hint_mode {
        RightHintMode::None => {
            buf.set_stringn(now_x, y, "now", 3, muted);
        }
        RightHintMode::Compact => {
            let mut x = right_x.saturating_add(1);
            let sum_start = x;
            buf.set_stringn(x, y, key_label, key_w, body);
            x = x.saturating_add(key_w as u16);
            let lbl = " Summarize";
            let lbl_w = display_width(lbl);
            buf.set_stringn(x, y, lbl, lbl_w, muted);
            x = x.saturating_add(lbl_w as u16);
            if let Some(hit) = state.keymap().click_target(
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::RangeSummary),
            ) {
                state
                    .hit_map_mut()
                    .push(Rect::new(sum_start, y, x.saturating_sub(sum_start), 1), hit);
            }
            buf.set_stringn(now_x, y, "now", 3, muted);
        }
        RightHintMode::Full => {
            let mut x = right_x.saturating_add(1);
            let sum_start = x;
            buf.set_stringn(x, y, key_label, key_w, body);
            x = x.saturating_add(key_w as u16);
            let lbl = " Summarize ";
            let lbl_w = display_width(lbl);
            buf.set_stringn(x, y, lbl, lbl_w, muted);
            x = x.saturating_add(lbl_w as u16);
            let range_text = state.live.timeline_cache.hint_range_text.as_str();
            let range_w = display_width(range_text);
            buf.set_stringn(x, y, range_text, range_w, muted);
            x = x.saturating_add(range_w as u16);
            if let Some(hit) = state.keymap().click_target(
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::RangeSummary),
            ) {
                state
                    .hit_map_mut()
                    .push(Rect::new(sum_start, y, x.saturating_sub(sum_start), 1), hit);
            }
            let sep = " · ";
            let sep_w = display_width(sep);
            buf.set_stringn(x, y, sep, sep_w, muted);
            x = x.saturating_add(sep_w as u16);
            buf.set_stringn(x, y, "Esc", 3, body);
            state
                .hit_map_mut()
                .push(Rect::new(x, y, 3, 1), HitTarget::Key(KeyCode::Esc));
            buf.set_stringn(now_x, y, "now", 3, muted);
        }
    }
}

/// Renders the small floating annotation popover directly above the bottom timeline bar when
/// hovered or click-pinned (`annot-plan` H-3, H-4, H-5).
pub(crate) fn render_timeline_popover(interior: Rect, state: &mut TuiState, buf: &mut Buffer) {
    state.live.timeline_popover_rect = None;
    state.live.timeline_popover_items.clear();

    let Some(popover) = state.live.timeline_popover else {
        return;
    };
    let Some(bar_layout) = state.live.timeline_bar_layout else {
        return;
    };
    let avail_above = bar_layout.bar.y.saturating_sub(interior.y);
    if avail_above < 3 || interior.width < POPOVER_MIN_WIDTH as u16 {
        return;
    }

    let offset = state.local_offset();
    let mut rows: [Option<(Timestamp, String)>; TIMELINE_POPOVER_MAX_ITEMS] =
        [const { None }; TIMELINE_POPOVER_MAX_ITEMS];
    let mut count = 0usize;
    let mut max_line_w = 0usize;
    for item in state.live.timeline_cache.items_near_col(popover.col) {
        let line = format_timeline_annotation(item.at, item.kind, &item.text, offset);
        max_line_w = max_line_w.max(display_width(&line));
        rows[count] = Some((item.at, line));
        count += 1;
        if count >= TIMELINE_POPOVER_MAX_ITEMS {
            break;
        }
    }
    if count == 0 {
        return;
    }

    let max_visible = usize::from(avail_above.saturating_sub(2)).min(count);
    if max_visible == 0 {
        return;
    }
    let max_box_w = usize::from(interior.width.saturating_sub(2)).min(POPOVER_MAX_WIDTH);
    let box_w = (max_line_w + 4).clamp(POPOVER_MIN_WIDTH.min(max_box_w), max_box_w) as u16;
    let box_h = (max_visible + 2) as u16;
    let box_y = bar_layout.bar.y.saturating_sub(box_h);

    let marker_x = bar_layout.track_x.saturating_add(
        popover
            .col
            .min(usize::from(bar_layout.track_w.saturating_sub(1))) as u16,
    );
    let min_x = interior.x.saturating_add(1);
    let max_x = interior
        .x
        .saturating_add(interior.width.saturating_sub(1).saturating_sub(box_w))
        .max(min_x);
    let box_x = marker_x.saturating_sub(box_w / 2).clamp(min_x, max_x);
    let box_rect = Rect::new(box_x, box_y, box_w, box_h);

    let theme = state.theme();
    let rule = theme.rule();
    let body = theme.body();
    let inner_w = usize::from(box_w.saturating_sub(2));
    let text_w = usize::from(box_w.saturating_sub(4));

    // Clear interior and draw rounded single-line box border.
    for row in 0..box_h {
        let y = box_y.saturating_add(row);
        for col in 0..box_w {
            let x = box_x.saturating_add(col);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_style(ratatui::style::Style::default());
            }
        }
    }
    buf.set_stringn(box_x, box_y, "╭", 1, rule);
    for dx in 0..inner_w {
        buf.set_stringn(box_x.saturating_add(1 + dx as u16), box_y, "─", 1, rule);
    }
    buf.set_stringn(box_x.saturating_add(box_w - 1), box_y, "╮", 1, rule);

    let bot_y = box_y.saturating_add(box_h - 1);
    buf.set_stringn(box_x, bot_y, "╰", 1, rule);
    for dx in 0..inner_w {
        buf.set_stringn(box_x.saturating_add(1 + dx as u16), bot_y, "─", 1, rule);
    }
    buf.set_stringn(box_x.saturating_add(box_w - 1), bot_y, "╯", 1, rule);

    for (idx, entry) in rows.iter().take(max_visible).enumerate() {
        let Some((ts, text)) = entry.as_ref() else {
            continue;
        };
        let y = box_y.saturating_add(1 + idx as u16);
        buf.set_stringn(box_x, y, "│", 1, rule);
        buf.set_stringn(box_x.saturating_add(box_w - 1), y, "│", 1, rule);
        let clipped = truncate_to_width(text, text_w);
        buf.set_stringn(box_x.saturating_add(2), y, &clipped, text_w, body);
        state.live.timeline_popover_items.push((
            Rect::new(box_x.saturating_add(1), y, box_w.saturating_sub(2), 1),
            *ts,
        ));
    }

    state.live.timeline_popover_rect = Some(box_rect);
}

impl TuiState {
    /// Handles buttonless pointer movement (`MouseInput::Hover`, `annot-plan` H-3).
    ///
    /// Returns `true` ONLY when the timeline annotation popover actually opens, moves to a
    /// different marker column, or closes; all other hover movement returns `false` (no redraw).
    pub(crate) fn handle_timeline_hover(&mut self, x: u16, y: u16) -> bool {
        let blocked = self.active_tab != ActiveTab::Live
            || self.is_settings_open()
            || self.range_summary_ui.open
            || self.live.save_panel.is_some()
            || self.live.lang_panel.is_some()
            || self.live.timeline_drag.is_some();
        if blocked {
            if matches!(self.live.timeline_popover, Some(p) if !p.pinned) {
                self.live.timeline_popover = None;
                return true;
            }
            return false;
        }

        if matches!(self.live.timeline_popover, Some(p) if p.pinned) {
            return false;
        }

        if self.hit_map.hit(x, y) == Some(HitTarget::TimelineMarker) {
            if let Some(layout) = self.live.timeline_bar_layout {
                let col = layout.screen_x_to_col(x);
                if self.live.timeline_cache.has_items_near_col(col) {
                    let next = Some(TimelinePopover { col, pinned: false });
                    if self.live.timeline_popover != next {
                        self.live.timeline_popover = next;
                        return true;
                    }
                    return false;
                }
            }
        }

        if let (Some(_), Some(rect)) = (self.live.timeline_popover, self.live.timeline_popover_rect)
        {
            if rect_contains(rect, x, y) {
                return false;
            }
        }

        if self.live.timeline_popover.take().is_some() {
            return true;
        }
        false
    }
}

pub(crate) const fn rect_contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x.saturating_add(r.width) && y >= r.y && y < r.y.saturating_add(r.height)
}

fn visible_translation_time_range(state: &TuiState) -> Option<(Timestamp, Timestamp)> {
    let meta = &state.live.row_meta;
    let starts = &state.live.row_line_starts;
    if meta.is_empty() || starts.is_empty() {
        return None;
    }
    let total = state.live.last_total_lines;
    let vp_h = state.live.last_viewport_height;
    if total == 0 || vp_h == 0 {
        return None;
    }
    let max_scroll = total.saturating_sub(vp_h);
    let scroll_top = if state.live.follow {
        max_scroll
    } else {
        state.live.scroll_top.min(max_scroll)
    };
    let visible_end = scroll_top.saturating_add(vp_h).min(total);
    if visible_end <= scroll_top {
        return None;
    }

    let usable_len = starts.len().min(meta.len());
    let first_idx = starts[..usable_len]
        .partition_point(|&s| s <= scroll_top)
        .saturating_sub(1)
        .min(usable_len - 1);
    let last_idx = starts[..usable_len]
        .partition_point(|&s| s < visible_end)
        .saturating_sub(1)
        .min(usable_len - 1);

    let a = meta[first_idx].at;
    let b = meta[last_idx].at;
    Some(if a <= b { (a, b) } else { (b, a) })
}
