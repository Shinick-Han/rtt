//! Shared outer frame, tab bar, bottom hints, status bar, and common draw helpers.

pub(crate) mod ctx;
pub(crate) mod hints;
pub(crate) mod status_bar;
pub(crate) mod tabs;

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Frame;
use rtt_runtime::APP_VERSION;

use crate::chrome::ctx::RenderCtx;
use crate::chrome::hints::{render_bottom_border_hints, render_frameless_footer, BorderHintState};
use crate::chrome::status_bar::render_status_bar;
use crate::chrome::tabs::render_top_border_tabs;
use crate::current_renderer::CurrentSentenceRenderer;
use crate::hit::{HitMap, HitTarget};
use crate::screens::live::notes::render_notes_content;
use crate::screens::live::render::render_live_content;
use crate::screens::player::render::render_player_content;
use crate::screens::sessions::render::render_sessions_content;
use crate::screens::settings::render::render_settings_tab_content;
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
    let area = frame.area();
    if area.width >= MIN_FRAMED_WIDTH && area.height >= MIN_FRAMED_HEIGHT {
        render_framed(frame, state, current_renderer);
    } else {
        render_frameless_live(frame, state, current_renderer);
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
    let hint_state = BorderHintState {
        context: state.active_key_context(),
        active_tab,
        display_mode: mode,
        lang_panel_open: state.is_lang_panel_open(),
        reply_open: state.is_reply_open(),
        reply_generating: state.is_reply_generating(),
        rename_active: state.rename_buffer().is_some(),
        explorer_open: state.is_explorer_open(),
        settings_subview_open: state.settings_tab().captures_all_keys(),
    };
    let (throbber_state, hit_map) = state.throbber_and_hit_map_mut();
    let mut render_ctx = RenderCtx {
        theme,
        hit_map,
        throbber: throbber_state,
        now: Instant::now(),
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
    let recording = state.recording_badge().cloned();
    let pending_reviews = if active_tab == ActiveTab::Live {
        state.review_status().pending
    } else {
        0
    };
    let status_hit_map = if active_tab == ActiveTab::Live {
        Some(state.hit_map_mut())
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
        recording.as_ref(),
        mode,
        &languages,
        mic_mode,
        &mic_captions,
        pending_reviews,
        &cost_text,
        theme,
        status_hit_map,
        buf,
    );

    // 5. Interior content area (`x = 2..W-3` text, `x = W-2` inner right padding / scrollbar).
    let content_y = top_y.saturating_add(1);
    let content_h = bottom_border_y.saturating_sub(content_y);
    let content_x = left_x.saturating_add(2);
    let content_w = area.width.saturating_sub(4);
    let inner_w = area.width.saturating_sub(2);
    let sb_x = right_x.saturating_sub(1);

    match active_tab {
        ActiveTab::Live => {
            // LIVEUI M1 (L-2..L-7): side-by-side when frame inner width >= 100, stacked below 100.
            let wants_notes = state.should_show_notes_pane();
            if inner_w >= 100 {
                if wants_notes {
                    let notes_box_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
                    let left_box_w = inner_w.saturating_sub(notes_box_w.saturating_add(1));
                    let sep_x = left_x.saturating_add(1).saturating_add(left_box_w);
                    let left_text_x = left_x.saturating_add(2);
                    let left_text_w = left_box_w.saturating_sub(2);
                    let left_sb_x = sep_x.saturating_sub(1);
                    let notes_box_x = sep_x.saturating_add(1);
                    let notes_text_x = sep_x.saturating_add(2);
                    let notes_text_w = notes_box_w.saturating_sub(2);

                    state.set_notes_pane_rendered(true);
                    state.hit_map_mut().push(
                        Rect::new(left_x.saturating_add(1), content_y, left_box_w, content_h),
                        HitTarget::LivePane,
                    );
                    state.hit_map_mut().push(
                        Rect::new(notes_box_x, content_y, notes_box_w, content_h),
                        HitTarget::NotesPane,
                    );

                    render_live_content(
                        Rect::new(left_text_x, content_y, left_text_w, content_h),
                        Rect::new(left_sb_x, content_y, 1, content_h),
                        state,
                        current_renderer,
                        buf,
                    );

                    for y in content_y..content_y.saturating_add(content_h) {
                        buf.set_stringn(sep_x, y, "│", 1, rule);
                    }

                    render_notes_content(
                        Rect::new(notes_text_x, content_y, notes_text_w, content_h),
                        Rect::new(sb_x, content_y, 1, content_h),
                        true,
                        state,
                        buf,
                    );
                } else {
                    state.set_notes_pane_rendered(false);
                    state.hit_map_mut().push(
                        Rect::new(left_x.saturating_add(1), content_y, inner_w, content_h),
                        HitTarget::LivePane,
                    );
                    render_live_content(
                        Rect::new(content_x, content_y, content_w, content_h),
                        Rect::new(sb_x, content_y, 1, content_h),
                        state,
                        current_renderer,
                        buf,
                    );
                }
            } else {
                let notes_h = ((usize::from(content_h) * 35) / 100).clamp(5, 12) as u16;
                let stacked_needed = notes_h.saturating_add(1);
                let live_h_with_notes = content_h.saturating_sub(stacked_needed);
                let show_notes = wants_notes
                    && live_h_with_notes >= 6
                    && !state.is_lang_panel_open()
                    && !state.is_reply_open();
                if show_notes {
                    state.set_notes_pane_rendered(true);
                    let notes_focused = state.live_focus() == LiveFocus::Notes;
                    state.hit_map_mut().push(
                        Rect::new(
                            left_x.saturating_add(1),
                            content_y,
                            inner_w,
                            live_h_with_notes,
                        ),
                        HitTarget::LivePane,
                    );
                    render_live_content(
                        Rect::new(content_x, content_y, content_w, live_h_with_notes),
                        Rect::new(sb_x, content_y, 1, live_h_with_notes),
                        state,
                        current_renderer,
                        buf,
                    );
                    let sep_y = content_y.saturating_add(live_h_with_notes);
                    let sep_w = usize::from(inner_w);
                    if sep_w > 0 {
                        buf.set_stringn(
                            left_x.saturating_add(1),
                            sep_y,
                            "─".repeat(sep_w),
                            sep_w,
                            rule,
                        );
                        let label = " Notes ";
                        let label_w = display_width(label);
                        if sep_w >= label_w.saturating_add(2) {
                            let label_style = if notes_focused {
                                theme.primary_bold()
                            } else {
                                theme.muted()
                            };
                            buf.set_stringn(
                                left_x.saturating_add(2),
                                sep_y,
                                label,
                                label_w,
                                label_style,
                            );
                        }
                    }
                    state.hit_map_mut().push(
                        Rect::new(
                            left_x.saturating_add(1),
                            sep_y,
                            inner_w,
                            notes_h.saturating_add(1),
                        ),
                        HitTarget::NotesPane,
                    );
                    let notes_y = sep_y.saturating_add(1);
                    render_notes_content(
                        Rect::new(content_x, notes_y, content_w, notes_h),
                        Rect::new(sb_x, notes_y, 1, notes_h),
                        false,
                        state,
                        buf,
                    );
                } else {
                    state.set_notes_pane_rendered(false);
                    state.hit_map_mut().push(
                        Rect::new(left_x.saturating_add(1), content_y, inner_w, content_h),
                        HitTarget::LivePane,
                    );
                    render_live_content(
                        Rect::new(content_x, content_y, content_w, content_h),
                        Rect::new(sb_x, content_y, 1, content_h),
                        state,
                        current_renderer,
                        buf,
                    );
                }
            }
        }
        ActiveTab::Sessions => {
            render_sessions_content(
                Rect::new(content_x, content_y, content_w, content_h),
                Rect::new(sb_x, content_y, 1, content_h),
                state,
                buf,
            );
        }
        ActiveTab::Player => {
            render_player_content(
                Rect::new(content_x, content_y, content_w, content_h),
                Rect::new(sb_x, content_y, 1, content_h),
                state,
                buf,
            );
        }
        ActiveTab::Settings => {
            let status = state.settings_status().clone();
            let exe_path = state.exe_path_display().to_string();
            let mut settings_tab = state.settings_tab().clone();
            let (throbber_state, hit_map) = state.throbber_and_hit_map_mut();
            render_settings_tab_content(
                Rect::new(content_x, content_y, content_w, content_h),
                Rect::new(sb_x, content_y, 1, content_h),
                &mut settings_tab,
                &status,
                &languages,
                APP_VERSION,
                &exe_path,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
            *state.settings_tab_mut() = settings_tab;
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
    let mode = state.display_mode();
    let lang_panel_open = state.is_lang_panel_open();
    let reply_open = state.is_reply_open();
    let reply_generating = state.is_reply_generating();
    render_frameless_footer(
        Rect::new(inner_x, footer_y, inner_w, footer_h),
        &cost_text,
        mode,
        lang_panel_open,
        reply_open,
        reply_generating,
        theme,
        state.throbber_state_mut(),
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
