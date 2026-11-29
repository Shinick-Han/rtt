//! Ad-hoc range summary popup, key bindings, mouse scrolling, and Markdown rendering
//! (`timeline-plan` section 4, S-1..S-5).

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use rtt_core::{RangeSummaryState, RangeSummaryView, Timestamp, UiCommand};
use time::{Month, OffsetDateTime, UtcOffset};

use crate::chrome::ctx::RenderCtx;
use crate::chrome::hints::{
    border_hint_segments_to_spans, border_hint_segments_width, register_hint_segment_hits,
    select_hint_candidate_with,
};
use crate::chrome::{
    render_scrollbar, scrollbar_scroll_top, StyledSpanLine, MIN_FRAMED_HEIGHT, MIN_FRAMED_WIDTH,
};
use crate::hit::{HitTarget, MouseInput, ScrollTarget, WHEEL_STEP};
use crate::keymap::{
    Action, Binding, BindingId, HintCandidates, HintItem, KeyContext, KeyMatch, ModMatch,
    ScrollStep,
};
use crate::screens::settings::dropdown::{clear_box_area, draw_rounded_box};
use crate::screens::settings::render::render_spinner_line;
use crate::state::{TuiAction, TuiState, COPY_FEEDBACK_DURATION};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width, wrap_text};

/// Maximum width of the centered range summary popup (matches Settings popup).
const POPUP_MAX_WIDTH: u16 = 78;

/// Maximum height of the centered range summary popup.
const POPUP_MAX_HEIGHT: u16 = 20;

/// Notice shown when `range_summary` is triggered with no selection, no timeline range,
/// and no previous summary (`timeline-plan` S-1.4).
pub const RANGE_SUMMARY_EMPTY_NOTICE: &str = "Select lines or drag on the timeline first.";

/// Binding identifiers owned by the Range Summary popup (`KeyContext::RangeSummary*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RangeSummaryBinding {
    Save,
    Copy,
    Close,
    ToggleOrRetry,
    ScrollLineUp,
    ScrollPageUp,
    ScrollLineDown,
    ScrollPageDown,
    ScrollHome,
    ScrollEnd,
}

const B_RS_SAVE: BindingId = BindingId::RangeSummary(RangeSummaryBinding::Save);
const B_RS_COPY: BindingId = BindingId::RangeSummary(RangeSummaryBinding::Copy);
const B_RS_CLOSE: BindingId = BindingId::RangeSummary(RangeSummaryBinding::Close);
const B_RS_TOGGLE_RETRY: BindingId = BindingId::RangeSummary(RangeSummaryBinding::ToggleOrRetry);

const BINDING_RS_SAVE: Binding = Binding {
    id: B_RS_SAVE,
    keys: &[
        KeyMatch::new(KeyCode::Char('s'), ModMatch::CtrlNoAlt),
        KeyMatch::new(KeyCode::Char('S'), ModMatch::CtrlNoAlt),
        // hangul-ok-begin: Korean IME key alias for Ctrl+S (keep-plan 3.4)
        KeyMatch::new(KeyCode::Char('ㄴ'), ModMatch::CtrlNoAlt),
        // hangul-ok-end
    ],
    hint_key: "Ctrl+S",
    hint_label: " Save",
    clickable: true,
    action: Action::RangeSummarySave,
};

const BINDING_RS_COPY: Binding = Binding {
    id: B_RS_COPY,
    keys: &[
        KeyMatch::new(KeyCode::Char('c'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('C'), ModMatch::NoCtrlAlt),
        // hangul-ok-begin: Korean IME key alias for c
        KeyMatch::new(KeyCode::Char('ㅊ'), ModMatch::NoCtrlAlt),
        // hangul-ok-end
    ],
    hint_key: "c",
    hint_label: " Copy",
    clickable: true,
    action: Action::RangeSummaryCopy,
};

const BINDING_RS_CLOSE: Binding = Binding {
    id: B_RS_CLOSE,
    keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
    hint_key: "Esc",
    hint_label: " Close",
    clickable: true,
    action: Action::RangeSummaryClose,
};

const BINDING_RS_TOGGLE_RETRY: Binding = Binding {
    id: B_RS_TOGGLE_RETRY,
    keys: &[KeyMatch::new(KeyCode::F(8), ModMatch::ShiftNoCtrlAlt)],
    hint_key: "Shift+F8",
    hint_label: " Retry",
    clickable: true,
    action: Action::RangeSummary,
};

const BINDING_RS_SCROLL_UP: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollLineUp),
    keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
    hint_key: "↑",
    hint_label: "",
    clickable: false,
    action: Action::ScrollUp(ScrollStep::Line),
};

const BINDING_RS_PAGE_UP: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollPageUp),
    keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
    hint_key: "PgUp",
    hint_label: "",
    clickable: false,
    action: Action::ScrollUp(ScrollStep::Page),
};

const BINDING_RS_SCROLL_DOWN: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollLineDown),
    keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
    hint_key: "↓",
    hint_label: "",
    clickable: false,
    action: Action::ScrollDown(ScrollStep::Line),
};

const BINDING_RS_PAGE_DOWN: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollPageDown),
    keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
    hint_key: "PgDn",
    hint_label: "",
    clickable: false,
    action: Action::ScrollDown(ScrollStep::Page),
};

const BINDING_RS_HOME: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollHome),
    keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
    hint_key: "Home",
    hint_label: "",
    clickable: false,
    action: Action::Home,
};

const BINDING_RS_END: Binding = Binding {
    id: BindingId::RangeSummary(RangeSummaryBinding::ScrollEnd),
    keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
    hint_key: "End",
    hint_label: "",
    clickable: false,
    action: Action::End,
};

const RANGE_SUMMARY_BINDINGS: &[Binding] = &[
    BINDING_RS_SAVE,
    BINDING_RS_COPY,
    BINDING_RS_CLOSE,
    BINDING_RS_TOGGLE_RETRY,
    BINDING_RS_SCROLL_UP,
    BINDING_RS_PAGE_UP,
    BINDING_RS_SCROLL_DOWN,
    BINDING_RS_PAGE_DOWN,
    BINDING_RS_HOME,
    BINDING_RS_END,
];

const RANGE_SUMMARY_FAILED_BINDINGS: &[Binding] = &[
    BINDING_RS_TOGGLE_RETRY,
    BINDING_RS_CLOSE,
    BINDING_RS_SCROLL_UP,
    BINDING_RS_PAGE_UP,
    BINDING_RS_SCROLL_DOWN,
    BINDING_RS_PAGE_DOWN,
    BINDING_RS_HOME,
    BINDING_RS_END,
];

const RANGE_SUMMARY_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_RS_SAVE),
        HintItem::Sep,
        HintItem::Full(B_RS_COPY),
        HintItem::Sep,
        HintItem::Full(B_RS_CLOSE),
    ],
    &[
        HintItem::Full(B_RS_COPY),
        HintItem::Sep,
        HintItem::Full(B_RS_CLOSE),
    ],
    &[HintItem::Full(B_RS_CLOSE)],
];

const RANGE_SUMMARY_FAILED_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_RS_TOGGLE_RETRY),
        HintItem::Sep,
        HintItem::Full(B_RS_CLOSE),
    ],
    &[HintItem::Full(B_RS_CLOSE)],
];

/// Returns key bindings for [`KeyContext::RangeSummary`] and [`KeyContext::RangeSummaryFailed`].
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::RangeSummary => RANGE_SUMMARY_BINDINGS,
        KeyContext::RangeSummaryFailed => RANGE_SUMMARY_FAILED_BINDINGS,
        _ => &[],
    }
}

/// Returns bottom-border hint candidates for the range summary popup.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::RangeSummary => RANGE_SUMMARY_HINTS,
        KeyContext::RangeSummaryFailed => RANGE_SUMMARY_FAILED_HINTS,
        _ => &[],
    }
}

/// Cached wrapped Markdown / error lines for zero per-frame allocations.
#[derive(Debug, Default)]
struct RangeSummaryLineCache {
    source_text: String,
    is_failed: bool,
    width: usize,
    theme: Option<Theme>,
    lines: Vec<StyledSpanLine>,
}

impl RangeSummaryLineCache {
    fn ensure_lines(
        &mut self,
        text: &str,
        is_failed: bool,
        width: usize,
        theme: Theme,
    ) -> &[StyledSpanLine] {
        if self.width == width
            && self.is_failed == is_failed
            && self.theme == Some(theme)
            && self.source_text == text
        {
            return &self.lines;
        }
        self.source_text.clear();
        self.source_text.push_str(text);
        self.is_failed = is_failed;
        self.width = width;
        self.theme = Some(theme);
        self.lines = if is_failed {
            let danger = theme.danger();
            wrap_text(text, width)
                .into_iter()
                .map(|line| vec![(line, danger)])
                .collect()
        } else {
            build_markdown_lines(text, width, theme)
        };
        &self.lines
    }
}

/// UI state for the centered ad-hoc range summary popup (`timeline-plan` S-3..S-5).
#[derive(Debug, Default)]
pub(crate) struct RangeSummaryUiState {
    pub(crate) open: bool,
    pub(crate) scroll_top: usize,
    pub(crate) total_lines: usize,
    pub(crate) viewport_height: usize,
    pub(crate) popup_rect: Rect,
    pub(crate) scrollbar_rect: Rect,
    pub(crate) scrollbar_dragging: bool,
    cache: RangeSummaryLineCache,
}

/// Computes the centered range summary popup rectangle for terminal `area` (`timeline-plan` S-3).
#[must_use]
pub fn compute_range_summary_popup_rect(area: Rect) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    if area.width < MIN_FRAMED_WIDTH || area.height < MIN_FRAMED_HEIGHT {
        return area;
    }
    let width = POPUP_MAX_WIDTH.min(area.width.saturating_sub(4));
    let height = POPUP_MAX_HEIGHT.min(area.height.saturating_sub(4));
    let x = area.x.saturating_add(area.width.saturating_sub(width) / 2);
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

/// Formats the popup header title in `Summary · Nov 29 14:02–14:35` form (`timeline-plan` S-3).
#[must_use]
pub fn format_range_summary_header(from: Timestamp, to: Timestamp, offset: UtcOffset) -> String {
    let start = to_local_dt(from, offset);
    let end = to_local_dt(to, offset);
    let start_month = month_abbrev(start.month());
    if start.date() == end.date() {
        format!(
            "Summary · {start_month} {:02} {:02}:{:02}\u{2013}{:02}:{:02}",
            start.day(),
            start.hour(),
            start.minute(),
            end.hour(),
            end.minute()
        )
    } else {
        let end_month = month_abbrev(end.month());
        format!(
            "Summary · {start_month} {:02} {:02}:{:02}\u{2013}{end_month} {:02} {:02}:{:02}",
            start.day(),
            start.hour(),
            start.minute(),
            end.day(),
            end.hour(),
            end.minute()
        )
    }
}

fn format_provisional_title(from: Timestamp, to: Timestamp, offset: UtcOffset) -> String {
    let start = to_local_dt(from, offset);
    let end = to_local_dt(to, offset);
    if start.date() == end.date() {
        format!(
            "Range {:02}:{:02}\u{2013}{:02}:{:02}",
            start.hour(),
            start.minute(),
            end.hour(),
            end.minute()
        )
    } else {
        format!(
            "Range {} {:02} {:02}:{:02}\u{2013}{} {:02} {:02}:{:02}",
            month_abbrev(start.month()),
            start.day(),
            start.hour(),
            start.minute(),
            month_abbrev(end.month()),
            end.day(),
            end.hour(),
            end.minute()
        )
    }
}

fn to_local_dt(ts: Timestamp, offset: UtcOffset) -> OffsetDateTime {
    let nanos = i128::from(ts.as_millis()) * 1_000_000;
    OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset)
}

const fn month_abbrev(month: Month) -> &'static str {
    match month {
        Month::January => "Jan",
        Month::February => "Feb",
        Month::March => "Mar",
        Month::April => "Apr",
        Month::May => "May",
        Month::June => "Jun",
        Month::July => "Jul",
        Month::August => "Aug",
        Month::September => "Sep",
        Month::October => "Oct",
        Month::November => "Nov",
        Month::December => "Dec",
    }
}

/// Renders Markdown summary lines using the same heading/bullet rules as the Live Notes summary pane.
pub(crate) fn build_markdown_lines(
    markdown: &str,
    width: usize,
    theme: Theme,
) -> Vec<StyledSpanLine> {
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let mut out: Vec<StyledSpanLine> = Vec::new();

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_end().trim_start();
        if trimmed.is_empty() {
            if !out.is_empty() && !out.last().is_some_and(Vec::is_empty) {
                out.push(Vec::new());
            }
            continue;
        }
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

/// Renders the centered range summary popup over the current frame (`timeline-plan` S-3).
pub(crate) fn render_range_summary_popup(area: Rect, state: &mut TuiState, buf: &mut Buffer) {
    let popup = compute_range_summary_popup_rect(area);
    state.range_summary_ui.popup_rect = popup;
    state.range_summary_ui.scrollbar_rect = Rect::default();
    if popup.width == 0 || popup.height == 0 {
        return;
    }

    let theme = state.theme();
    let offset = state.local_offset();
    let active_ctx = state.active_key_context();
    let view = state.range_summary.clone();

    // Drop occluded hit regions from the underlying screen so background targets cannot fire.
    state.hit_map_mut().clear();
    clear_box_area(popup, area.x, buf);

    let has_frame = popup.width >= 6 && popup.height >= 3;
    if has_frame {
        draw_rounded_box(popup, theme, buf);
        let header = view.as_ref().map_or_else(
            || "Summary".to_string(),
            |v| format_range_summary_header(v.from, v.to, offset),
        );
        render_popup_header(popup, &header, theme, buf);
    }

    let (text_area, sb_area) = if has_frame {
        let inner_h = popup.height.saturating_sub(2);
        (
            Rect::new(
                popup.x.saturating_add(2),
                popup.y.saturating_add(1),
                popup.width.saturating_sub(4),
                inner_h,
            ),
            Rect::new(
                popup.right().saturating_sub(2),
                popup.y.saturating_add(1),
                1,
                inner_h,
            ),
        )
    } else {
        (
            popup,
            Rect::new(popup.right().saturating_sub(1), popup.y, 1, popup.height),
        )
    };

    render_popup_body(text_area, sb_area, view.as_ref(), state, buf);

    if has_frame {
        let (throbber, hit_map, keymap) = state.render_parts_mut();
        let mut ctx = RenderCtx {
            theme,
            hit_map,
            throbber,
            now: Instant::now(),
        };
        render_popup_bottom_hints(popup, active_ctx, keymap, &mut ctx, buf);
    }
}

fn render_popup_header(popup: Rect, header: &str, theme: Theme, buf: &mut Buffer) {
    let inner_w = usize::from(popup.width.saturating_sub(2));
    if inner_w < 4 {
        return;
    }
    let avail = inner_w.saturating_sub(2);
    let clipped = truncate_to_width(header, avail);
    let mut spans: StyledSpanLine = vec![(" ".to_string(), theme.rule())];
    if let Some((lead, rest)) = clipped.split_once(" · ") {
        spans.push((lead.to_string(), theme.primary_bold()));
        spans.push((format!(" · {rest}"), theme.muted()));
    } else {
        spans.push((clipped, theme.primary_bold()));
    }
    spans.push((" ".to_string(), theme.rule()));
    render_span_line_clipped(popup.x.saturating_add(1), popup.y, inner_w, &spans, buf);
}

fn render_popup_body(
    text_area: Rect,
    sb_area: Rect,
    view: Option<&RangeSummaryView>,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    let viewport_h = usize::from(text_area.height);
    if width == 0 || viewport_h == 0 {
        state.range_summary_ui.total_lines = 0;
        state.range_summary_ui.viewport_height = 0;
        return;
    }
    let theme = state.theme();

    let Some(view) = view else {
        state.range_summary_ui.total_lines = 0;
        state.range_summary_ui.viewport_height = viewport_h;
        return;
    };

    match &view.state {
        RangeSummaryState::Loading => {
            state.range_summary_ui.total_lines = 1;
            state.range_summary_ui.viewport_height = viewport_h;
            state.range_summary_ui.scroll_top = 0;
            let (throbber, _) = state.throbber_and_hit_map_mut();
            render_spinner_line(
                text_area.x,
                text_area.y,
                width,
                "Summarizing range…",
                theme,
                throbber,
                buf,
            );
        }
        RangeSummaryState::Writing(text) if text.trim().is_empty() => {
            state.range_summary_ui.total_lines = 1;
            state.range_summary_ui.viewport_height = viewport_h;
            state.range_summary_ui.scroll_top = 0;
            let (throbber, _) = state.throbber_and_hit_map_mut();
            render_spinner_line(
                text_area.x,
                text_area.y,
                width,
                "Summarizing range…",
                theme,
                throbber,
                buf,
            );
        }
        RangeSummaryState::Writing(text)
        | RangeSummaryState::Done { text, .. }
        | RangeSummaryState::Failed(text) => {
            let is_failed = matches!(view.state, RangeSummaryState::Failed(_));
            let lines = state
                .range_summary_ui
                .cache
                .ensure_lines(text, is_failed, width, theme);
            let total_lines = lines.len();
            let max_scroll = total_lines.saturating_sub(viewport_h);
            let scroll_top = state.range_summary_ui.scroll_top.min(max_scroll);

            for (row_offset, spans) in lines.iter().skip(scroll_top).take(viewport_h).enumerate() {
                if !spans.is_empty() {
                    let y = text_area.y.saturating_add(row_offset as u16);
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
            }

            state.range_summary_ui.total_lines = total_lines;
            state.range_summary_ui.viewport_height = viewport_h;
            state.range_summary_ui.scroll_top = scroll_top;

            if total_lines > viewport_h {
                render_scrollbar(sb_area, total_lines, viewport_h, scroll_top, theme, buf);
                state
                    .hit_map_mut()
                    .push(sb_area, HitTarget::Scrollbar(ScrollTarget::RangeSummary));
                state.range_summary_ui.scrollbar_rect = sb_area;
            }
        }
    }
}

fn render_popup_bottom_hints(
    popup: Rect,
    key_ctx: KeyContext,
    keymap: &crate::key_config::RuntimeKeymap,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let inner_w = usize::from(popup.width.saturating_sub(2));
    let trailing_rule = 1usize;
    let max_hint_w = inner_w.saturating_sub(trailing_rule.saturating_add(2));
    if max_hint_w == 0 {
        return;
    }
    let Some(segments) = select_hint_candidate_with(keymap, key_ctx, inner_w, max_hint_w) else {
        return;
    };
    let rule = ctx.theme.rule();
    let y = popup.bottom().saturating_sub(1);
    let hint_w = border_hint_segments_width(&segments);
    let padded_w = hint_w.saturating_add(2);
    let start_x = popup
        .x
        .saturating_add(popup.width.saturating_sub(1 + trailing_rule as u16))
        .saturating_sub(padded_w as u16);

    let mut spans: StyledSpanLine = Vec::with_capacity(segments.len() + 2);
    spans.push((" ".to_string(), rule));
    spans.extend(border_hint_segments_to_spans(&segments, ctx.theme));
    spans.push((" ".to_string(), rule));
    render_span_line_clipped(start_x, y, padded_w, &spans, buf);
    register_hint_segment_hits(start_x.saturating_add(1), y, hint_w, &segments, ctx.hit_map);
}

impl TuiState {
    /// Returns `true` when the centered ad-hoc range summary popup is open (`timeline-plan` S-3).
    #[must_use]
    pub const fn is_range_summary_open(&self) -> bool {
        self.range_summary_ui.open
    }

    /// Returns the current vertical scroll offset inside the range summary popup.
    #[must_use]
    pub const fn range_summary_scroll_top(&self) -> usize {
        self.range_summary_ui.scroll_top
    }

    /// Sets the bottom timeline selected range (used by W2 timeline drag and unit/UI tests).
    pub fn set_timeline_range(&mut self, range: Option<(Timestamp, Timestamp)>) {
        self.live.timeline_range = range;
    }

    /// Closes the range summary popup while keeping the last summary result stored (`timeline-plan` S-4).
    pub fn close_range_summary(&mut self) -> bool {
        if !self.range_summary_ui.open {
            return false;
        }
        self.range_summary_ui.open = false;
        self.range_summary_ui.scrollbar_dragging = false;
        true
    }

    /// Returns `true` when the range summary popup is visible and animating a loading spinner.
    pub(crate) fn range_summary_needs_spinner(&self) -> bool {
        if !self.range_summary_ui.open {
            return false;
        }
        match self.range_summary.as_ref().map(|v| &v.state) {
            Some(RangeSummaryState::Loading) => true,
            Some(RangeSummaryState::Writing(text)) => text.trim().is_empty(),
            _ => false,
        }
    }

    /// Executes the `range_summary` key (`Shift+F8` default) in S-1 / S-3 / S-5 priority order.
    pub(crate) fn trigger_range_summary(&mut self) -> (bool, TuiAction) {
        if self.range_summary_ui.open {
            if let Some(view) = self.range_summary.as_ref() {
                if matches!(view.state, RangeSummaryState::Failed(_)) {
                    return self.start_range_summary_request(view.from, view.to);
                }
            }
            // S-5: Pressing Shift+F8 while the summary popup is open closes it without re-requesting.
            return (self.close_range_summary(), TuiAction::None);
        }

        if let Some((from, to)) = self.selection_time_range() {
            return self.start_range_summary_request(from, to);
        }
        if let Some((from, to)) = self.timeline_range() {
            return self.start_range_summary_request(from, to);
        }
        if self.range_summary.is_some() {
            self.range_summary_ui.open = true;
            return (true, TuiAction::None);
        }

        self.notice_text = RANGE_SUMMARY_EMPTY_NOTICE.to_string();
        (true, TuiAction::None)
    }

    fn start_range_summary_request(&mut self, from: Timestamp, to: Timestamp) -> (bool, TuiAction) {
        if self.notice_text == RANGE_SUMMARY_EMPTY_NOTICE {
            self.notice_text.clear();
        }
        let title = format_provisional_title(from, to, self.local_offset());
        self.range_summary = Some(RangeSummaryView {
            from,
            to,
            title,
            state: RangeSummaryState::Loading,
        });
        self.range_summary_ui.open = true;
        self.range_summary_ui.scroll_top = 0;
        self.range_summary_ui.scrollbar_dragging = false;
        (
            true,
            TuiAction::Command(UiCommand::RequestRangeSummary { from, to }),
        )
    }

    /// Handles a key event while the range summary popup modal is open (`timeline-plan` S-3..S-5).
    pub(crate) fn handle_range_summary_key(
        &mut self,
        primary: KeyContext,
        key: KeyEvent,
        now: Instant,
    ) -> (bool, TuiAction) {
        if let Some(binding) = self.keymap.lookup(KeyContext::Global, &key) {
            if binding.action == Action::Quit {
                return (false, TuiAction::Command(UiCommand::Quit));
            }
        }
        let Some(binding) = self.keymap.lookup(primary, &key) else {
            return (false, TuiAction::None);
        };
        let action = binding.action;
        match action {
            Action::RangeSummaryClose => (self.close_range_summary(), TuiAction::None),
            Action::RangeSummary => self.trigger_range_summary(),
            Action::RangeSummaryCopy => self.copy_range_summary(now),
            Action::RangeSummarySave => self.save_range_summary(),
            Action::ScrollUp(step) => (self.range_summary_scroll_up(step), TuiAction::None),
            Action::ScrollDown(step) => (self.range_summary_scroll_down(step), TuiAction::None),
            Action::Home => (self.range_summary_scroll_home(), TuiAction::None),
            Action::End => (self.range_summary_scroll_end(), TuiAction::None),
            _ => (false, TuiAction::None),
        }
    }

    fn copy_range_summary(&mut self, now: Instant) -> (bool, TuiAction) {
        let text = match self.range_summary.as_ref().map(|v| &v.state) {
            Some(RangeSummaryState::Writing(t)) | Some(RangeSummaryState::Done { text: t, .. })
                if !t.is_empty() =>
            {
                t.clone()
            }
            _ => return (false, TuiAction::None),
        };
        self.live.selection.copied_until = Some(now + COPY_FEEDBACK_DURATION);
        (true, TuiAction::CopyToClipboard(text))
    }

    fn save_range_summary(&mut self) -> (bool, TuiAction) {
        if matches!(
            self.range_summary.as_ref().map(|v| &v.state),
            Some(RangeSummaryState::Done { .. })
        ) {
            (false, TuiAction::Command(UiCommand::SaveRangeSummary))
        } else {
            (false, TuiAction::None)
        }
    }

    fn range_summary_step_lines(&self, step: ScrollStep) -> usize {
        match step {
            ScrollStep::Line => 1,
            ScrollStep::Page => self
                .range_summary_ui
                .viewport_height
                .saturating_sub(1)
                .max(1),
        }
    }

    pub(crate) fn range_summary_scroll_up(&mut self, step: ScrollStep) -> bool {
        let delta = self.range_summary_step_lines(step);
        self.range_summary_scroll_up_lines(delta)
    }

    pub(crate) fn range_summary_scroll_down(&mut self, step: ScrollStep) -> bool {
        let delta = self.range_summary_step_lines(step);
        self.range_summary_scroll_down_lines(delta)
    }

    pub(crate) fn range_summary_scroll_up_lines(&mut self, delta: usize) -> bool {
        let prev = self.range_summary_ui.scroll_top;
        self.range_summary_ui.scroll_top = prev.saturating_sub(delta);
        self.range_summary_ui.scroll_top != prev
    }

    pub(crate) fn range_summary_scroll_down_lines(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .range_summary_ui
            .total_lines
            .saturating_sub(self.range_summary_ui.viewport_height);
        let prev = self.range_summary_ui.scroll_top;
        self.range_summary_ui.scroll_top = prev.saturating_add(delta).min(max_scroll);
        self.range_summary_ui.scroll_top != prev
    }

    fn range_summary_scroll_home(&mut self) -> bool {
        let prev = self.range_summary_ui.scroll_top;
        self.range_summary_ui.scroll_top = 0;
        prev != 0
    }

    fn range_summary_scroll_end(&mut self) -> bool {
        let max_scroll = self
            .range_summary_ui
            .total_lines
            .saturating_sub(self.range_summary_ui.viewport_height);
        let prev = self.range_summary_ui.scroll_top;
        self.range_summary_ui.scroll_top = max_scroll;
        self.range_summary_ui.scroll_top != prev
    }

    /// Handles scrollbar drag and wheel events for the range summary popup.
    pub(crate) fn mouse_range_summary(&mut self, input: MouseInput) -> (bool, TuiAction) {
        if !self.range_summary_ui.open {
            return (false, TuiAction::None);
        }
        match input {
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::RangeSummary,
                y,
            } => {
                self.range_summary_ui.scrollbar_dragging = true;
                (self.drag_range_summary_scrollbar(y), TuiAction::None)
            }
            MouseInput::ScrollbarDragMove { y } => {
                if !self.range_summary_ui.scrollbar_dragging {
                    return (false, TuiAction::None);
                }
                (self.drag_range_summary_scrollbar(y), TuiAction::None)
            }
            MouseInput::ScrollbarDragEnd => {
                self.range_summary_ui.scrollbar_dragging = false;
                (false, TuiAction::None)
            }
            MouseInput::Wheel {
                target: HitTarget::Scrollbar(ScrollTarget::RangeSummary),
                down,
            } => {
                let changed = if down {
                    self.range_summary_scroll_down_lines(WHEEL_STEP)
                } else {
                    self.range_summary_scroll_up_lines(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn drag_range_summary_scrollbar(&mut self, y: u16) -> bool {
        let sb = self.range_summary_ui.scrollbar_rect;
        let total = self.range_summary_ui.total_lines;
        let viewport_h = self.range_summary_ui.viewport_height;
        if sb.height == 0 || viewport_h == 0 || total <= viewport_h {
            return false;
        }
        let target_top = scrollbar_scroll_top(sb, total, viewport_h, y);
        let prev = self.range_summary_ui.scroll_top;
        self.range_summary_ui.scroll_top = target_top;
        self.range_summary_ui.scroll_top != prev
    }

    /// Handles raw mouse events that did not hit an explicit `HitTarget` while the range summary
    /// popup is open:
    /// - Left-click outside `popup_rect` closes the popup (S-4).
    /// - Vertical wheel inside `popup_rect` (when not dragging scrollbar) scrolls the body (S-3).
    pub(crate) fn handle_range_summary_untargeted_mouse(
        &mut self,
        ev: ratatui::crossterm::event::MouseEvent,
    ) -> (bool, TuiAction) {
        if ev
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return (false, TuiAction::None);
        }
        let r = self.range_summary_ui.popup_rect;
        let inside = ev.column >= r.x
            && ev.column < r.x.saturating_add(r.width)
            && ev.row >= r.y
            && ev.row < r.y.saturating_add(r.height);
        match ev.kind {
            ratatui::crossterm::event::MouseEventKind::Down(
                ratatui::crossterm::event::MouseButton::Left,
            ) if !inside => (self.close_range_summary(), TuiAction::None),
            ratatui::crossterm::event::MouseEventKind::ScrollUp
                if inside && !self.range_summary_ui.scrollbar_dragging =>
            {
                (
                    self.range_summary_scroll_up_lines(WHEEL_STEP),
                    TuiAction::None,
                )
            }
            ratatui::crossterm::event::MouseEventKind::ScrollDown
                if inside && !self.range_summary_ui.scrollbar_dragging =>
            {
                (
                    self.range_summary_scroll_down_lines(WHEEL_STEP),
                    TuiAction::None,
                )
            }
            _ => (false, TuiAction::None),
        }
    }
}
