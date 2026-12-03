//! Shared outer frame, tab bar, bottom hints, status bar, and common draw helpers.

pub(crate) mod ctx;
pub(crate) mod hints;
pub(crate) mod status_bar;
pub(crate) mod tabs;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Frame;

use crate::chrome::ctx::RenderCtx;
use crate::chrome::hints::{render_bottom_border_hints, render_frameless_footer, BorderHintState};
use crate::chrome::status_bar::{render_status_bar, StatusBarState};
use crate::chrome::tabs::render_top_border_tabs;
use crate::current_renderer::CurrentSentenceRenderer;
use crate::hit::{HitMap, HitTarget};
use crate::layout::{live_layout, NotesSplit, Splitter};
use crate::screens::live::notes::render_notes_content;
use crate::screens::live::render::render_live_content;
use crate::screens::live::say::{render_say_content, say_border_label};
use crate::screens::live::timeline_bar::{render_timeline_bar, render_timeline_popover};
use crate::screens::player::render::render_player_content;
use crate::screens::range_summary::render_range_summary_popup;
use crate::screens::sessions::render::render_sessions_content;
use crate::screens::settings::render::render_settings_popup;
use crate::state::{ActiveTab, AlertLine, LiveFocus, TuiState};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width, wrap_text};

const MAX_RAW_ALERT_LINES: usize = 3;

/// Single-cell thumb glyph used for the vertical history scrollbar (R2-2).
pub const SCROLLBAR_THUMB_SYMBOL: &str = "│";

/// Minimum total terminal height required to insert the 1-row blank spacer above the footer
/// in frameless narrow mode (R3b).
pub const MIN_HEIGHT_FOR_FOOTER_SPACER: u16 = 8;

/// Minimum terminal width required to draw the outer rounded frame and tab bar (U-4).
pub const MIN_FRAMED_WIDTH: u16 = 40;

/// Minimum terminal height required to draw the outer rounded frame and tab bar (U-4).
pub const MIN_FRAMED_HEIGHT: u16 = 10;

pub(crate) type StyledSpanLine = Vec<(String, Style)>;

/// Renders the full RTT terminal screen into `frame`.
///
/// - When `width >= 40` and `height >= 10`, renders the rounded single-line frame (U-1..U-3):
///   top border with tabs, inner padded content (`x = 2..W-3`, scrollbar at `W-2`), bottom border
///   with right-aligned key hints, and outer status bar on the bottom row.
/// - When `width < 40` or `height < 10`, falls back to the frameless R3b Live layout (U-4).
pub fn render_tui<R: CurrentSentenceRenderer>(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    current_renderer: &R,
) {
    state.hit_map_mut().clear();
    state.clear_say_cursor_position();
    state.clear_memo_cursor_position();
    let area = frame.area();
    if area.width >= MIN_FRAMED_WIDTH && area.height >= MIN_FRAMED_HEIGHT {
        render_framed(frame, state, current_renderer);
    } else {
        render_frameless_live(frame, state, current_renderer);
    }
    if state.is_settings_open() {
        let buf = frame.buffer_mut();
        render_settings_popup(area, state, buf);
    } else if state.is_range_summary_open() {
        let buf = frame.buffer_mut();
        render_range_summary_popup(area, state, buf);
    }
    if !state.mouse_enabled() {
        state.hit_map_mut().clear();
    }
}

/// Framed layout (U-1..U-3) for `width >= 40` and `height >= 10`.
fn render_framed<R: CurrentSentenceRenderer>(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    current_renderer: &R,
) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let theme = state.theme();
    let rule = theme.rule();

    let top_y = area.y;
    let bottom_border_y = area.y.saturating_add(area.height.saturating_sub(2));
    let status_y = area.y.saturating_add(area.height.saturating_sub(1));
    let left_x = area.x;
    let right_x = area.x.saturating_add(area.width.saturating_sub(1));

    // 1. Top border with inline tabs (U-1, U-2, M-6).
    let visible_tabs = state.visible_tabs();
    let active_tab = state.active_tab();
    render_top_border_tabs(
        Rect::new(left_x, top_y, area.width, 1),
        visible_tabs,
        active_tab,
        theme,
        state.hit_map_mut(),
        buf,
    );

    // 2. Left & right vertical border lines for the interior rows.
    for y in (top_y.saturating_add(1))..bottom_border_y {
        buf.set_stringn(left_x, y, "│", 1, rule);
        buf.set_stringn(right_x, y, "│", 1, rule);
    }

    // 3. Bottom border with right-aligned key hints (U-1, R4-4, U-L3, onboard U-4, M-5).
    let mode = state.display_mode();
    let active_ctx = state.background_key_context();
    let lang_panel_open = state.is_lang_panel_open() || state.is_save_panel_open();
    let has_translation_selection =
        active_tab == ActiveTab::Live && state.selection_time_range().is_some();
    let (throbber_state, hit_map, keymap) = state.render_parts_mut();
    let hint_state = BorderHintState {
        context: active_ctx,
        active_tab,
        lang_panel_open,
        has_translation_selection,
        keymap,
    };
    let mut render_ctx = RenderCtx {
        theme,
        hit_map,
        throbber: throbber_state,
    };
    render_bottom_border_hints(
        Rect::new(left_x, bottom_border_y, area.width, 1),
        &hint_state,
        &mut render_ctx,
        buf,
    );

    // 4. Outer status bar below the frame (U-3, MU-2, MU-3, U-L2, onboard U-5, liveui M-7, review R-18).
    let cost_text = state.status_bar_cost_text();
    let mic_mode = state.mic_mode();
    let mic_captions = state.mic_captions_state().clone();
    let languages = state.language_status().clone();
    let streaming = state.settings.running_engine.is_streaming();
    let recording = state.recording_badge().cloned();
    let pending_reviews = if active_tab == ActiveTab::Live {
        state.review_status().pending
    } else {
        0
    };
    let copied_notice = state.is_selection_copied();
    let (hit_map, keymap) = state.hit_map_and_keymap_mut();
    let status_bar = StatusBarState {
        recording: recording.as_ref(),
        mode,
        languages: &languages,
        streaming,
        mic_mode,
        mic_captions: &mic_captions,
        pending_reviews,
        cost_text: &cost_text,
        copied_notice,
        keymap,
    };
    let status_hit_map = if active_tab == ActiveTab::Live {
        Some(hit_map)
    } else {
        None
    };
    render_status_bar(
        Rect::new(
            left_x.saturating_add(1),
            status_y,
            area.width.saturating_sub(2),
            1,
        ),
        &status_bar,
        theme,
        status_hit_map,
        buf,
    );

    // 5. Interior content area (`x = 2..W-3` text, `x = W-2` inner right padding / scrollbar).
    let interior = FramedInterior {
        left_x,
        content_x: left_x.saturating_add(2),
        content_y: top_y.saturating_add(1),
        content_w: area.width.saturating_sub(4),
        content_h: bottom_border_y.saturating_sub(top_y.saturating_add(1)),
        inner_w: area.width.saturating_sub(2),
        sb_x: right_x.saturating_sub(1),
    };

    match active_tab {
        ActiveTab::Live => render_framed_live(interior, state, current_renderer, buf),
        ActiveTab::Sessions => {
            render_sessions_content(interior.text_rect(), interior.sb_rect(), state, buf);
        }
        ActiveTab::Player => {
            render_player_content(interior.text_rect(), interior.sb_rect(), state, buf);
        }
    }

    if active_tab == ActiveTab::Live && !state.is_settings_open() && !state.is_range_summary_open()
    {
        if let Some((cx, cy)) = state.active_live_cursor_position() {
            frame.set_cursor_position((cx, cy));
        }
    }
}

#[derive(Clone, Copy)]
struct FramedInterior {
    left_x: u16,
    content_x: u16,
    content_y: u16,
    content_w: u16,
    content_h: u16,
    inner_w: u16,
    sb_x: u16,
}

impl FramedInterior {
    fn text_rect(self) -> Rect {
        Rect::new(
            self.content_x,
            self.content_y,
            self.content_w,
            self.content_h,
        )
    }

    fn sb_rect(self) -> Rect {
        Rect::new(self.sb_x, self.content_y, 1, self.content_h)
    }
}

fn pane_text_rect(pane: Rect) -> Rect {
    Rect::new(
        pane.x.saturating_add(1),
        pane.y,
        pane.width.saturating_sub(2),
        pane.height,
    )
}

fn pane_sb_rect(pane: Rect) -> Rect {
    Rect::new(
        pane.x.saturating_add(pane.width.saturating_sub(1)),
        pane.y,
        1,
        pane.height,
    )
}

fn render_framed_live<R: CurrentSentenceRenderer>(
    interior: FramedInterior,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    let interior_rect = Rect::new(
        interior.left_x.saturating_add(1),
        interior.content_y,
        interior.inner_w,
        interior.content_h,
    );
    state.set_last_live_interior(interior_rect);
    state.clear_live_scrollbar_rects();

    let layout = live_layout(
        interior_rect,
        &state.pane_sizes(),
        state.live_layout_flags(),
    );
    let is_wide = layout.splitter_rect(Splitter::NotesWidth).is_some();

    state.set_notes_pane_rendered(layout.notes.is_some());
    state.set_say_pane_rendered(layout.say.is_some());

    // 1. Translation pane.
    state
        .hit_map_mut()
        .push(layout.translation, HitTarget::LivePane);
    render_live_content(
        pane_text_rect(layout.translation),
        pane_sb_rect(layout.translation),
        state,
        current_renderer,
        buf,
    );

    // 2. Notes pane (if visible).
    if let Some(notes_rect) = layout.notes {
        let split = layout
            .notes_split
            .unwrap_or_else(|| NotesSplit::unsplit(notes_rect));
        state.hit_map_mut().push(notes_rect, HitTarget::NotesPane);
        render_notes_content(
            pane_text_rect(notes_rect),
            pane_sb_rect(notes_rect),
            is_wide,
            split,
            state,
            buf,
        );
    }

    // 3. Say pane (if visible).
    if let Some(say_rect) = layout.say {
        state.hit_map_mut().push(say_rect, HitTarget::SayPane);
        render_say_content(pane_text_rect(say_rect), pane_sb_rect(say_rect), state, buf);
    }

    // 4. Bottom timeline bar (if visible, `timeline-plan` T-1).
    if let Some(timeline_rect) = layout.timeline {
        render_timeline_bar(timeline_rect, state, buf);
    }

    // 5. Draggable pane splitters (registered last so border clicks never focus adjacent panes).
    for &(rect, splitter) in &layout.splitters {
        render_live_splitter(rect, splitter, state, buf);
        state
            .hit_map_mut()
            .push(rect, HitTarget::Splitter(splitter));
    }

    // 6. Floating timeline annotation popover above the timeline bar (`annot-plan` H-3..H-5).
    render_timeline_popover(interior_rect, state, buf);
}

fn render_live_splitter(rect: Rect, splitter: Splitter, state: &TuiState, buf: &mut Buffer) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let theme = state.theme();
    let rule = theme.rule();

    match splitter {
        Splitter::NotesWidth => {
            for y in rect.y..rect.y.saturating_add(rect.height) {
                buf.set_stringn(rect.x, y, "│", 1, rule);
            }
        }
        Splitter::NotesHeight => {
            let sep_w = usize::from(rect.width);
            buf.set_stringn(rect.x, rect.y, "─".repeat(sep_w), sep_w, rule);
            let label = " Notes ";
            let label_w = display_width(label);
            if sep_w >= label_w.saturating_add(2) {
                let style = if state.live_focus() == LiveFocus::Notes {
                    theme.primary_bold()
                } else {
                    theme.muted()
                };
                buf.set_stringn(rect.x.saturating_add(1), rect.y, label, label_w, style);
            }
        }
        Splitter::SayHeight => {
            let sep_w = usize::from(rect.width);
            buf.set_stringn(rect.x, rect.y, "─".repeat(sep_w), sep_w, rule);
            let full_label = say_border_label(state.language_status());
            let label = if sep_w >= display_width(&full_label).saturating_add(2) {
                full_label
            } else {
                " Say ".to_string()
            };
            let label_w = display_width(&label);
            if sep_w >= label_w.saturating_add(2) {
                let style = if state.live_focus() == LiveFocus::Say {
                    theme.primary_bold()
                } else {
                    theme.muted()
                };
                buf.set_stringn(rect.x.saturating_add(1), rect.y, &label, label_w, style);
            }
        }
        Splitter::SummaryHeight | Splitter::SummaryWidth => {
            // Rendered inside `render_notes_content` (summary header rule in wide layout,
            // vertical `│` column in narrow layout) so outer splitter pass never clobbers notes.
        }
    }
}

/// Frameless narrow-window fallback (R3b layout) used when `width < 40` or `height < 10` (U-4, L-10).
fn render_frameless_live<R: CurrentSentenceRenderer>(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    current_renderer: &R,
) {
    state.set_notes_pane_rendered(false);
    state.set_say_pane_rendered(false);
    state.clear_live_scrollbar_rects();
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

    let footer_h: u16 = 1;
    let footer_y = area.y.saturating_add(area.height.saturating_sub(footer_h));
    let cost_text = state.status_bar_cost_text();
    let key_ctx = state.frameless_live_key_context();
    let (throbber_state, hit_map, keymap) = state.render_parts_mut();
    let mut render_ctx = RenderCtx {
        theme,
        hit_map,
        throbber: throbber_state,
    };
    render_frameless_footer(
        Rect::new(inner_x, footer_y, inner_w, footer_h),
        &cost_text,
        key_ctx,
        keymap,
        &mut render_ctx,
        buf,
    );

    let remaining_h = area
        .height
        .saturating_sub(footer_h)
        .saturating_sub(footer_spacer_h);
    if remaining_h == 0 {
        state.sync_scroll_metrics(0, 0);
        return;
    }

    state.hit_map_mut().push(
        Rect::new(inner_x, area.y, inner_w, remaining_h),
        HitTarget::LivePane,
    );
    render_live_content(
        Rect::new(inner_x, area.y, inner_w, remaining_h),
        Rect::new(scrollbar_x, area.y, 1, remaining_h),
        state,
        current_renderer,
        buf,
    );
}

/// Maps a pointer row `y` onto the target `scroll_top` for a vertical scrollbar column
/// (`sbdrag-plan` SB-2, C0-3).
///
/// - Clamps `y - sb_area.y` to `0..=(h - 1)` so dragging above or below the scrollbar reaches
///   the top (`0`) or bottom (`max_scroll`).
/// - Rounds `p * max_scroll / (h - 1)` to the nearest integer without overflowing.
/// - Returns `0` when `sb_area.height <= 1` or content does not overflow `viewport_h`.
pub(crate) fn scrollbar_scroll_top(
    sb_area: Rect,
    total_lines: usize,
    viewport_h: usize,
    y: u16,
) -> usize {
    let max_scroll = total_lines.saturating_sub(viewport_h);
    if sb_area.height <= 1 || max_scroll == 0 {
        return 0;
    }
    let max_p = usize::from(sb_area.height - 1);
    let p = usize::from(y.saturating_sub(sb_area.y)).min(max_p);
    let num = (p as u128) * (max_scroll as u128) + (max_p as u128) / 2;
    (num / (max_p as u128)) as usize
}

pub(crate) fn render_scrollbar(
    sb_area: Rect,
    total_lines: usize,
    viewport_h: usize,
    scroll_top: usize,
    theme: Theme,
    buf: &mut Buffer,
) {
    if sb_area.height == 0 || total_lines <= viewport_h {
        return;
    }
    let max_scroll = total_lines.saturating_sub(viewport_h);
    let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
        .viewport_content_length(viewport_h)
        .position(scroll_top.min(max_scroll));
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(None)
        .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
        .thumb_style(theme.rule());
    StatefulWidget::render(scrollbar, sb_area, buf, &mut sb_state);
}

pub(crate) type HitStyledSpanLine = Vec<(String, Style, Option<HitTarget>)>;

pub(crate) fn render_hit_span_line_clipped(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style, Option<HitTarget>)],
    mut hit_map: Option<&mut HitMap>,
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for (text, style, target) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            let cell_x = x.saturating_add(cursor as u16);
            buf.set_stringn(cell_x, y, &clipped, w, *style);
            if let Some(ref mut map) = hit_map {
                let w_u16 = w as u16;
                match (active_hit, *target) {
                    (Some((hx, hw, ht)), Some(t)) if ht == t && hx.saturating_add(hw) == cell_x => {
                        active_hit = Some((hx, hw.saturating_add(w_u16), ht));
                    }
                    (prev, next) => {
                        if let Some((hx, hw, ht)) = prev {
                            map.push(Rect::new(hx, y, hw, 1), ht);
                        }
                        active_hit = next.map(|t| (cell_x, w_u16, t));
                    }
                }
            }
            cursor = cursor.saturating_add(w);
        }
    }
    if let (Some(map), Some((hx, hw, ht))) = (hit_map, active_hit) {
        map.push(Rect::new(hx, y, hw, 1), ht);
    }
}

pub(crate) fn render_styled_lines(area: Rect, lines: &[(String, Style)], buf: &mut Buffer) {
    for (idx, (text, style)) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y.saturating_add(idx as u16);
        buf.set_stringn(area.x, y, text, usize::from(area.width), *style);
    }
}

pub(crate) fn render_span_lines(area: Rect, lines: &[StyledSpanLine], buf: &mut Buffer) {
    let max_width = usize::from(area.width);
    for (idx, spans) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y.saturating_add(idx as u16);
        render_span_line_clipped(area.x, y, max_width, spans, buf);
    }
}

pub(crate) fn build_alert_lines(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_scroll_top_handles_edges_clamping_and_rounding() {
        let sb = Rect::new(78, 3, 1, 11); // h = 11 -> max_p = 10, rows 3..=13

        // Top row and above top clamp to 0.
        assert_eq!(scrollbar_scroll_top(sb, 100, 10, 0), 0);
        assert_eq!(scrollbar_scroll_top(sb, 100, 10, 3), 0);

        // Bottom row and below bottom clamp to max_scroll (= 90).
        assert_eq!(scrollbar_scroll_top(sb, 100, 10, 13), 90);
        assert_eq!(scrollbar_scroll_top(sb, 100, 10, 25), 90);

        // Midpoint: p = 5, max_p = 10, max_scroll = 90 -> 45.
        assert_eq!(scrollbar_scroll_top(sb, 100, 10, 8), 45);

        // Rounding check with odd max_p = 3 (h = 4, rows 5..=8), max_scroll = 10:
        // p = 0 -> 0, p = 1 -> round(10/3) = 3, p = 2 -> round(20/3) = 7, p = 3 -> 10.
        let sb4 = Rect::new(10, 5, 1, 4);
        assert_eq!(scrollbar_scroll_top(sb4, 20, 10, 5), 0);
        assert_eq!(scrollbar_scroll_top(sb4, 20, 10, 6), 3);
        assert_eq!(scrollbar_scroll_top(sb4, 20, 10, 7), 7);
        assert_eq!(scrollbar_scroll_top(sb4, 20, 10, 8), 10);

        // Half-way rounding check: max_p = 4 (h = 5), max_scroll = 2:
        // p = 1 -> 2/4 = 0.5 -> 1; p = 3 -> 6/4 = 1.5 -> 2.
        let sb5 = Rect::new(10, 2, 1, 5);
        assert_eq!(scrollbar_scroll_top(sb5, 12, 10, 3), 1);
        assert_eq!(scrollbar_scroll_top(sb5, 12, 10, 5), 2);
    }

    #[test]
    fn scrollbar_scroll_top_degenerate_height_or_no_overflow_returns_zero() {
        assert_eq!(scrollbar_scroll_top(Rect::new(10, 2, 1, 0), 50, 10, 2), 0);
        assert_eq!(scrollbar_scroll_top(Rect::new(10, 2, 1, 1), 50, 10, 2), 0);
        assert_eq!(scrollbar_scroll_top(Rect::new(10, 2, 1, 10), 10, 10, 7), 0);
        assert_eq!(scrollbar_scroll_top(Rect::new(10, 2, 1, 10), 5, 10, 7), 0);
    }
}
