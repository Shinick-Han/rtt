//! Ratatui layout, outer rounded frame with tabs/status bar (session-plan.md U-1..U-5),
//! narrow frameless fallback (R3b), and role-themed rendering for RTT TUI.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Frame;
use rtt_core::{CaptionLocale, ExportState, Speaker, SummaryState};
use rtt_runtime::APP_VERSION;
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, PlayerStatus,
};
use rtt_uicommon::format::{FormattedRow, RowStateKind};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::current_renderer::{CurrentSentenceInput, CurrentSentenceRenderer};
use crate::hit::{HitMap, HitTarget};
use crate::settings_ui::render_settings_tab_content;
use crate::state::{
    format_duration_compact, format_elapsed_hms, format_level_meter, format_note_hm,
    format_review_state, format_session_datetime, ActiveTab, AlertLine, DisplayMode, LangPanelRow,
    LangPanelState, LiveFocus, RecordingBadge, TuiState, COPIED_LABEL, NOTES_EMPTY_DISABLED_TEXT,
    NOTES_EMPTY_ENABLED_TEXT, NOTES_EXPORT_LOCAL_TEXT, NOTES_EXPORT_PENDING_TEXT,
    NOTES_UPDATING_TEXT, NOTES_WRITING_SUMMARY_TEXT,
};
use crate::theme::Theme;
use crate::wrap::{
    dialogue_item_width, display_width, middle_truncate_path, truncate_to_width,
    wrap_right_aligned, wrap_text,
};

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

type StyledSpanLine = Vec<(String, Style)>;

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
    let lang_panel_open = state.is_lang_panel_open();
    let reply_open = state.is_reply_open();
    let reply_generating = state.is_reply_generating();
    let rename_active = state.rename_buffer().is_some();
    let explorer_open = state.is_explorer_open();
    let settings_subview_open = state.settings_tab().captures_all_keys();
    let (throbber_state, hit_map) = state.throbber_and_hit_map_mut();
    render_bottom_border_hints(
        Rect::new(left_x, bottom_border_y, area.width, 1),
        active_tab,
        mode,
        lang_panel_open,
        reply_open,
        reply_generating,
        rename_active,
        explorer_open,
        settings_subview_open,
        theme,
        throbber_state,
        hit_map,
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

/// Renders the Live screen body (alert line, optional reply dock, and scrollable history)
/// inside `text_area`, with optional scrollbar in `sb_area`.
fn render_live_content<R: CurrentSentenceRenderer>(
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
        return;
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
        return;
    }

    // F10 language selection panel or structured reply dock above alert (U-L1, liveui 4.1).
    if let Some(panel) = state.lang_panel().cloned() {
        let installed = state.language_status().installed.clone();
        let (panel_lines, hint_segments) =
            build_lang_panel_lines(&panel, &installed, usize::from(text_area.width), theme);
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
                    hint_segments,
                    hit_map,
                );
            }
            remaining_h = remaining_h.saturating_sub(panel_h);
        }
    } else if state.is_reply_open() {
        let reply_lines = build_reply_lines(
            state.reply_options(),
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
    }
}

fn render_top_border_tabs(
    area: Rect,
    visible_tabs: &[ActiveTab],
    active_tab: ActiveTab,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let rule = theme.rule();
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));

    buf.set_stringn(area.x, y, "╭", 1, rule);
    buf.set_stringn(
        area.x.saturating_add(area.width.saturating_sub(1)),
        y,
        "╮",
        1,
        rule,
    );
    if inner_w > 0 {
        buf.set_stringn(
            area.x.saturating_add(1),
            y,
            "─".repeat(inner_w),
            inner_w,
            rule,
        );
    }

    let mut spans: StyledSpanLine = Vec::new();
    spans.push((" ".to_string(), rule));
    let mut rel_x = 1usize;
    let inner_x0 = area.x.saturating_add(1);
    for (idx, &tab) in visible_tabs.iter().enumerate() {
        if idx > 0 {
            let sep = " · ";
            spans.push((sep.to_string(), rule));
            rel_x = rel_x.saturating_add(display_width(sep));
        }
        let style = if tab == active_tab {
            theme.primary_bold()
        } else {
            theme.muted()
        };
        let label = tab.label();
        let label_w = display_width(label);
        if rel_x < inner_w {
            let vis_w = label_w.min(inner_w.saturating_sub(rel_x));
            if vis_w > 0 {
                hit_map.push(
                    Rect::new(inner_x0.saturating_add(rel_x as u16), y, vis_w as u16, 1),
                    HitTarget::Tab(tab),
                );
            }
        }
        rel_x = rel_x.saturating_add(label_w);
        spans.push((label.to_string(), style));
    }
    spans.push((" ".to_string(), rule));

    render_span_line_clipped(inner_x0, y, inner_w, &spans, buf);
}

type HintSegment = (&'static str, bool, Option<HitTarget>);

fn border_hint_segments_width(segments: &[HintSegment]) -> usize {
    segments
        .iter()
        .map(|(text, _, _)| display_width(text))
        .sum()
}

fn border_hint_segments_to_spans(segments: &[HintSegment], theme: Theme) -> StyledSpanLine {
    segments
        .iter()
        .map(|(text, is_key, _)| {
            let style = if *is_key { theme.body() } else { theme.muted() };
            ((*text).to_string(), style)
        })
        .collect()
}

fn register_hint_segment_hits(
    start_x: u16,
    y: u16,
    max_width: usize,
    segments: &[HintSegment],
    hit_map: &mut HitMap,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for &(text, _, target) in segments {
        if cursor >= max_width {
            break;
        }
        let w = display_width(text).min(max_width.saturating_sub(cursor));
        if w > 0 {
            let cell_x = start_x.saturating_add(cursor as u16);
            let w_u16 = w as u16;
            match (active_hit, target) {
                (Some((hx, hw, ht)), Some(t)) if ht == t && hx.saturating_add(hw) == cell_x => {
                    active_hit = Some((hx, hw.saturating_add(w_u16), ht));
                }
                (prev, next) => {
                    if let Some((hx, hw, ht)) = prev {
                        hit_map.push(Rect::new(hx, y, hw, 1), ht);
                    }
                    active_hit = next.map(|t| (cell_x, w_u16, t));
                }
            }
            cursor = cursor.saturating_add(w);
        }
    }
    if let Some((hx, hw, ht)) = active_hit {
        hit_map.push(Rect::new(hx, y, hw, 1), ht);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_bottom_border_hints(
    area: Rect,
    active_tab: ActiveTab,
    display_mode: DisplayMode,
    lang_panel_open: bool,
    reply_open: bool,
    reply_generating: bool,
    rename_active: bool,
    explorer_open: bool,
    settings_subview_open: bool,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let rule = theme.rule();
    let muted = theme.muted();
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));

    buf.set_stringn(area.x, y, "╰", 1, rule);
    buf.set_stringn(
        area.x.saturating_add(area.width.saturating_sub(1)),
        y,
        "╯",
        1,
        rule,
    );
    if inner_w > 0 {
        buf.set_stringn(
            area.x.saturating_add(1),
            y,
            "─".repeat(inner_w),
            inner_w,
            rule,
        );
    }

    // Reserve 1 "─" before `╯` and 1 leading/trailing space around hints inside `inner_w`.
    let trailing_rule = 1usize;
    let max_hint_w = inner_w.saturating_sub(trailing_rule.saturating_add(2));
    if max_hint_w == 0 {
        return;
    }

    if (active_tab == ActiveTab::Live && lang_panel_open)
        || (active_tab == ActiveTab::Settings && settings_subview_open)
    {
        // F10 language panel and Settings sub-views display their own key hints inside the pane.
        return;
    }

    const K_ENTER: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Enter));
    const K_ESC: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Esc));
    const K_TAB: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Tab));
    const K_SPACE: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char(' ')));
    const K_DEL: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Delete));
    const K_LEFT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Left));
    const K_RIGHT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Right));
    const K_UP: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Up));
    const K_DOWN: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Down));
    const K_Q: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char('q')));
    const K_N: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char('n')));
    const K_F2: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(2)));
    const K_F5: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(5)));
    const K_F6: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(6)));
    const K_F7: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(7)));
    const K_F8: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(8)));
    const K_F9: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(9)));
    const K_F10: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(10)));
    const K_CTRL_L: Option<HitTarget> = Some(HitTarget::KeyWith(
        KeyCode::Char('l'),
        KeyModifiers::CONTROL,
    ));

    if active_tab == ActiveTab::Live && reply_generating {
        let candidates: &[&[HintSegment]] = &[
            &[
                ("Suggesting… · ", false, None),
                ("q", true, K_Q),
                (" Quit", false, K_Q),
            ],
            &[("Suggesting…", false, None)],
        ];
        let spinner_prefix_w = 2usize;
        if let Some(segments) = candidates.iter().copied().find(|segs| {
            spinner_prefix_w.saturating_add(border_hint_segments_width(segs)) <= max_hint_w
        }) {
            let label_w = border_hint_segments_width(segments);
            let total_w = spinner_prefix_w.saturating_add(label_w);
            let padded_w = total_w.saturating_add(2);
            let start_x = area
                .x
                .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
                .saturating_sub(padded_w as u16);

            buf.set_stringn(start_x, y, " ", 1, rule);
            let throbber = Throbber::default()
                .style(muted)
                .throbber_style(muted)
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            StatefulWidget::render(
                throbber,
                Rect::new(start_x.saturating_add(1), y, spinner_prefix_w as u16, 1),
                buf,
                throbber_state,
            );
            let text_x = start_x.saturating_add(1 + spinner_prefix_w as u16);
            let spans = border_hint_segments_to_spans(segments, theme);
            render_span_line_clipped(text_x, y, label_w, &spans, buf);
            register_hint_segment_hits(text_x, y, label_w, segments, hit_map);
            buf.set_stringn(start_x.saturating_add(1 + total_w as u16), y, " ", 1, rule);
        }
        return;
    }

    let candidates: &[&[HintSegment]] = match active_tab {
        ActiveTab::Live if reply_open => &[
            &[
                ("1-3", true, None),
                (" Copy · ", false, None),
                ("Enter", true, K_ENTER),
                (" Retry", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("1-3", true, None),
                (" Copy · ", false, None),
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
            &[
                ("1-3", true, None),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Live if display_mode == DisplayMode::RecordOnly && inner_w >= 100 => &[
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Summary", false, K_F8),
                (" · ", false, None),
                ("n", true, K_N),
                (" Notes", false, K_N),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
        ],
        ActiveTab::Live if display_mode == DisplayMode::RecordOnly => &[
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("F2", true, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
        ActiveTab::Live if inner_w >= 100 => &[
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Summary", false, K_F8),
                (" · ", false, None),
                ("n", true, K_N),
                (" Notes", false, K_N),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
        ],
        ActiveTab::Live => &[
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
        ActiveTab::Sessions if rename_active => &[
            &[
                ("Enter", true, K_ENTER),
                (" Confirm", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Cancel", false, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Sessions if explorer_open => &[
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("←", true, K_LEFT),
                (" Up", false, K_LEFT),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Drives", false, K_F8),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Drives", false, K_F8),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Sessions => &[
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F5", true, K_F5),
                (" Resume", false, K_F5),
                (" · ", false, None),
                ("F6", true, K_F6),
                (" Rename", false, K_F6),
                (" · ", false, None),
                ("Del", true, K_DEL),
                (" Delete", false, K_DEL),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F5", true, K_F5),
                (" Resume", false, K_F5),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
        ],
        ActiveTab::Player => &[
            &[
                ("Space", true, K_SPACE),
                (" Play", false, K_SPACE),
                (" · ", false, None),
                ("←", true, K_LEFT),
                ("→", true, K_RIGHT),
                (" Seek · ", false, None),
                ("Enter", true, K_ENTER),
                (" Jump", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Space", true, K_SPACE),
                (" Play", false, K_SPACE),
                (" · ", false, None),
                ("←", true, K_LEFT),
                ("→", true, K_RIGHT),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Space", true, K_SPACE),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Settings => &[
            &[
                ("↑", true, K_UP),
                ("↓", true, K_DOWN),
                (" Move · ", false, None),
                ("Enter", true, K_ENTER),
                (" Change", false, K_ENTER),
                (" · ", false, None),
                ("Del", true, K_DEL),
                (" Delete key", false, K_DEL),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("↑", true, K_UP),
                ("↓", true, K_DOWN),
                (" Move · ", false, None),
                ("Enter", true, K_ENTER),
                (" Change", false, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
    };

    if let Some(segments) = candidates
        .iter()
        .copied()
        .find(|segs| border_hint_segments_width(segs) <= max_hint_w)
    {
        let hint_w = border_hint_segments_width(segments);
        let padded_w = hint_w.saturating_add(2);
        let start_x = area
            .x
            .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
            .saturating_sub(padded_w as u16);

        let mut spans: StyledSpanLine = Vec::with_capacity(segments.len() + 2);
        spans.push((" ".to_string(), rule));
        spans.extend(border_hint_segments_to_spans(segments, theme));
        spans.push((" ".to_string(), rule));
        render_span_line_clipped(start_x, y, padded_w, &spans, buf);
        register_hint_segment_hits(start_x.saturating_add(1), y, hint_w, segments, hit_map);
    }
}

/// Renders the Sessions screen (U-7) or the audio file explorer modal (U-9) inside the frame.
fn render_sessions_content(text_area: Rect, sb_area: Rect, state: &mut TuiState, buf: &mut Buffer) {
    let theme = state.theme();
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
    let body = theme.body();
    let selected_style = theme.selected();
    let rec_style = theme.recording();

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
        let empty_msg = truncate_to_width("No sessions · F2 Record · F7 Open file", width);
        buf.set_stringn(text_area.x, cur_y, &empty_msg, width, muted);
        return;
    }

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
        let y = cur_y.saturating_add(row_offset as u16);
        let is_selected = idx == selected_idx;
        let is_recording = rec_id.as_ref() == Some(&session.id);

        if is_selected {
            for dx in 0..text_area.width {
                buf[(text_area.x.saturating_add(dx), y)].set_style(selected_style);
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

        render_span_line_clipped(text_area.x, y, width, &spans, buf);
    }

    let visible_rows = total.saturating_sub(scroll_top).min(list_h);
    {
        let hit_map = state.hit_map_mut();
        for row_offset in 0..visible_rows {
            let idx = scroll_top + row_offset;
            let y = cur_y.saturating_add(row_offset as u16);
            hit_map.push(
                Rect::new(text_area.x, y, text_area.width, 1),
                HitTarget::SessionRow(idx),
            );
        }
    }

    if total > list_h {
        render_scrollbar(
            Rect::new(sb_area.x, cur_y, 1, rem_h),
            total,
            list_h,
            scroll_top,
            theme,
            buf,
        );
    }
}

/// Renders the Player screen (U-8) inside the frame:
/// - Top row: session title (+ live_transcribing badge)
/// - Middle rows: transcript list (translation on top, source below; current line `primary_bold`,
///   selected line `selected` background, others `body`/`muted`; or `"No transcript"`)
/// - Bottom row: progress bar (`━` elapsed `body`, `─` remaining `rule`, right-aligned `MM:SS / MM:SS`)
fn render_player_content(text_area: Rect, sb_area: Rect, state: &mut TuiState, buf: &mut Buffer) {
    let theme = state.theme();
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    let PlayerStatus::Open {
        title,
        duration_ms,
        position_ms,
        playing,
        finished,
        current_line,
        live_transcribing,
        ..
    } = state.player_status().clone()
    else {
        let msg = truncate_to_width("No playback open", usize::from(text_area.width));
        buf.set_stringn(
            text_area.x,
            text_area.y,
            &msg,
            usize::from(text_area.width),
            theme.muted(),
        );
        return;
    };

    let width = usize::from(text_area.width);
    let muted = theme.muted();
    let body = theme.body();
    let rule = theme.rule();
    let primary_bold = theme.primary_bold();
    let selected_style = theme.selected();

    // Row 0: Title (+ live_transcribing indicator when active).
    let mut top_y = text_area.y;
    let mut rem_h = text_area.height;
    let mut title_spans: StyledSpanLine = vec![(title, primary_bold)];
    if live_transcribing {
        title_spans.push((" · Transcribing live".to_string(), muted));
    }
    render_span_line_clipped(text_area.x, top_y, width, &title_spans, buf);
    top_y = top_y.saturating_add(1);
    rem_h = rem_h.saturating_sub(1);

    if rem_h == 0 {
        return;
    }

    // Optional bottom alert row (SessionUpdate::Notice / Error).
    if let Some(alert) = state.session_alert().cloned() {
        let alert_y = top_y.saturating_add(rem_h.saturating_sub(1));
        let style = if alert.is_error {
            theme.danger()
        } else {
            muted
        };
        let clipped = truncate_to_width(&alert.text, width);
        buf.set_stringn(text_area.x, alert_y, &clipped, width, style);
        rem_h = rem_h.saturating_sub(1);
        if rem_h == 0 {
            return;
        }
    }

    // Progress bar row at the bottom of the Player content area (U-8).
    let bar_y = top_y.saturating_add(rem_h.saturating_sub(1));
    render_player_progress_bar(
        Rect::new(text_area.x, bar_y, text_area.width, 1),
        position_ms,
        duration_ms,
        playing,
        finished,
        body,
        rule,
        muted,
        state.hit_map_mut(),
        buf,
    );
    rem_h = rem_h.saturating_sub(1);

    if rem_h == 0 {
        return;
    }

    // Blank spacer below title when height allows.
    if rem_h >= 3 {
        top_y = top_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }

    let list_h = usize::from(rem_h);
    if state.player_transcript().is_empty() {
        let _ = state.sync_player_scroll(0, list_h, None);
        let msg = truncate_to_width("No transcript", width);
        buf.set_stringn(text_area.x, top_y, &msg, width, muted);
        return;
    }

    // Build virtual wrapped transcript lines and track line spans for focus scrolling (U-8, MU-5).
    struct RenderedPlayerLine {
        item_idx: Option<usize>,
        text: String,
        x_offset: usize,
        style: Style,
        selected_bg: bool,
    }

    let dialogue_mode = state
        .player_transcript()
        .iter()
        .any(|item| item.speaker.is_some());
    let left_item_w = if dialogue_mode {
        dialogue_item_width(width)
    } else {
        width
    };
    let highlight_idx = if dialogue_mode {
        current_line.and_then(|cur| {
            let bound = cur.min(state.player_transcript().len().saturating_sub(1));
            state.player_transcript()[..=bound]
                .iter()
                .rposition(|l| l.speaker != Some(Speaker::Me))
        })
    } else {
        current_line
    };

    let is_following = state.is_player_following();
    let selected_item = state.player_selected();
    let mut lines: Vec<RenderedPlayerLine> = Vec::new();
    let mut item_ranges: Vec<(usize, usize)> = Vec::with_capacity(state.player_transcript().len());

    for (idx, item) in state.player_transcript().iter().enumerate() {
        if idx > 0 {
            lines.push(RenderedPlayerLine {
                item_idx: None,
                text: String::new(),
                x_offset: 0,
                style: Style::default(),
                selected_bg: false,
            });
        }
        let start = lines.len();
        let is_selected = !is_following && selected_item == idx;
        let is_me = dialogue_mode && item.speaker == Some(Speaker::Me);

        if is_me {
            // MU-4 / MU-5: Me lines right-aligned; English on top in body, optional Korean below in muted, no bold.
            for aligned in wrap_right_aligned(&item.source, width) {
                lines.push(RenderedPlayerLine {
                    item_idx: Some(idx),
                    text: aligned.text,
                    x_offset: aligned.x_offset,
                    style: body,
                    selected_bg: is_selected,
                });
            }
            if let Some(ref ko) = item.translation {
                if !ko.is_empty() {
                    for aligned in wrap_right_aligned(ko, width) {
                        lines.push(RenderedPlayerLine {
                            item_idx: Some(idx),
                            text: aligned.text,
                            x_offset: aligned.x_offset,
                            style: muted,
                            selected_bg: is_selected,
                        });
                    }
                }
            }
        } else {
            let is_current = highlight_idx == Some(idx);
            if let Some(ref ko) = item.translation {
                if !ko.is_empty() {
                    let ko_style = if is_current { primary_bold } else { body };
                    for wrapped in wrap_text(ko, left_item_w) {
                        lines.push(RenderedPlayerLine {
                            item_idx: Some(idx),
                            text: wrapped,
                            x_offset: 0,
                            style: ko_style,
                            selected_bg: is_selected,
                        });
                    }
                }
            }

            let en_style = if is_current && item.translation.as_deref().is_none_or(str::is_empty) {
                primary_bold
            } else {
                muted
            };
            for wrapped in wrap_text(&item.source, left_item_w) {
                lines.push(RenderedPlayerLine {
                    item_idx: Some(idx),
                    text: wrapped,
                    x_offset: 0,
                    style: en_style,
                    selected_bg: is_selected,
                });
            }
        }
        let end = lines.len();
        item_ranges.push((start, end));
    }

    let focus_idx = if is_following {
        current_line.or_else(|| {
            if live_transcribing {
                item_ranges.len().checked_sub(1)
            } else {
                None
            }
        })
    } else {
        Some(selected_item.min(item_ranges.len().saturating_sub(1)))
    };
    let focus_range = focus_idx.and_then(|i| item_ranges.get(i).copied());

    let total_lines = lines.len();
    let scroll_top = state.sync_player_scroll(total_lines, list_h, focus_range);

    for (row_offset, line) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = top_y.saturating_add(row_offset as u16);
        if line.selected_bg {
            for dx in 0..text_area.width {
                buf[(text_area.x.saturating_add(dx), y)].set_style(selected_style);
            }
        }
        if !line.text.is_empty() && line.x_offset < width {
            let draw_style = if line.selected_bg {
                line.style.patch(selected_style)
            } else {
                line.style
            };
            let avail_w = width.saturating_sub(line.x_offset);
            buf.set_stringn(
                text_area.x.saturating_add(line.x_offset as u16),
                y,
                &line.text,
                avail_w,
                draw_style,
            );
        }
        if let Some(item_idx) = line.item_idx {
            state.hit_map_mut().push(
                Rect::new(text_area.x, y, text_area.width, 1),
                HitTarget::PlayerLine(item_idx),
            );
        }
    }

    if total_lines > list_h {
        render_scrollbar(
            Rect::new(sb_area.x, top_y, 1, rem_h),
            total_lines,
            list_h,
            scroll_top,
            theme,
            buf,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_player_progress_bar(
    area: Rect,
    position_ms: u64,
    duration_ms: Option<u64>,
    playing: bool,
    finished: bool,
    body: Style,
    rule: Style,
    muted: Style,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let pos_str = format_duration_compact(position_ms);
    let dur_str = duration_ms.map_or_else(|| "--:--".to_string(), format_duration_compact);
    let status_tag = if finished {
        "Ended"
    } else if playing {
        "Playing"
    } else {
        "Paused"
    };
    let full_label = format!("{pos_str} / {dur_str} · {status_tag}");
    let short_label = format!("{pos_str} / {dur_str}");

    let label = if display_width(&full_label).saturating_add(4) <= width {
        full_label
    } else {
        short_label
    };
    let label_w = display_width(&label);

    if label_w >= width {
        let clipped = truncate_to_width(&label, width);
        buf.set_stringn(area.x, area.y, &clipped, width, muted);
        return;
    }

    let bar_w = width.saturating_sub(label_w.saturating_add(1));
    if bar_w > 0 {
        let filled = match duration_ms {
            Some(dur) if dur > 0 => {
                let clamped = position_ms.min(dur);
                ((u128::from(clamped) * (bar_w as u128)) / u128::from(dur)) as usize
            }
            _ => 0,
        }
        .min(bar_w);
        let remaining = bar_w.saturating_sub(filled);

        if filled > 0 {
            buf.set_stringn(area.x, area.y, "━".repeat(filled), filled, body);
        }
        if remaining > 0 {
            buf.set_stringn(
                area.x.saturating_add(filled as u16),
                area.y,
                "─".repeat(remaining),
                remaining,
                rule,
            );
        }

        let bar_w_u16 = bar_w as u16;
        hit_map.push(
            Rect::new(area.x, area.y, bar_w_u16, 1),
            HitTarget::PlayerProgress {
                x0: area.x,
                width: bar_w_u16,
            },
        );
    }

    let lx = area.x.saturating_add(width.saturating_sub(label_w) as u16);
    buf.set_stringn(lx, area.y, &label, label_w, muted);
}

/// Renders the embedded Live notes pane (`notes-plan` N-U2/N-U3/N-C1/N-C2/N-C7/N-C8,
/// `liveui-plan` L-5, L-7) inside `text_area`.
fn render_notes_content(
    text_area: Rect,
    sb_area: Rect,
    side_by_side: bool,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    if text_area.width == 0 || text_area.height == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        return;
    }

    let width = usize::from(text_area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let rule = theme.rule();
    let danger = theme.danger();

    let local_offset = state.local_offset();
    let notes_enabled = state.settings_status().notes_enabled;
    let notes_focused = state.live_focus() == LiveFocus::Notes;
    let notes = state.notes_view().clone();
    let export_state = state.notes_export().clone();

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

        let export_label = match &export_state {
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

    let list_h = usize::from(rem_h);
    if list_h == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        return;
    }

    let mut lines: Vec<StyledSpanLine> = Vec::new();

    if notes.id.is_none() {
        let empty_copy = if notes_enabled {
            NOTES_EMPTY_ENABLED_TEXT
        } else {
            NOTES_EMPTY_DISABLED_TEXT
        };
        for wrapped in wrap_text(empty_copy, width) {
            lines.push(vec![(wrapped, muted)]);
        }
    } else {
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
            let empty_copy = if notes_enabled {
                NOTES_EMPTY_ENABLED_TEXT
            } else {
                NOTES_EMPTY_DISABLED_TEXT
            };
            for wrapped in wrap_text(empty_copy, width) {
                lines.push(vec![(wrapped, muted)]);
            }
        }
    }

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

    let total_lines = lines.len();
    let scroll_top = state.sync_notes_scroll_metrics(total_lines, list_h);

    for (row_offset, spans) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = cur_y.saturating_add(row_offset as u16);
        if !spans.is_empty() {
            render_span_line_clipped(text_area.x, y, width, spans, buf);
        }
    }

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

fn render_scrollbar(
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

type HitStyledSpanLine = Vec<(String, Style, Option<HitTarget>)>;

fn render_hit_span_line_clipped(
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

fn build_mode_with_lang_spans(
    mode: DisplayMode,
    languages: &LanguageStatus,
    theme: Theme,
) -> Option<(HitStyledSpanLine, usize)> {
    const K_MODE: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(3)));
    const K_LANG: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(10)));

    if mode == DisplayMode::RecordOnly {
        return None;
    }

    let body = theme.body();
    let muted = theme.muted();
    let mode_label = mode.label();
    let mode_w = display_width(mode_label);

    match &languages.caption {
        CaptionLocaleState::Unknown => None,
        CaptionLocaleState::Set(loc) => match mode {
            DisplayMode::Translate => {
                let lang_text = format!("{}→{}", loc.lang().label(), languages.target.label());
                let style = if loc.lang() == languages.target {
                    muted
                } else {
                    body
                };
                let w = mode_w
                    .saturating_add(1)
                    .saturating_add(display_width(&lang_text));
                Some((
                    vec![
                        (mode_label.to_string(), style, K_MODE),
                        (" ".to_string(), style, None),
                        (lang_text, style, K_LANG),
                    ],
                    w,
                ))
            }
            DisplayMode::Transcribe => {
                let lang_text = loc.lang().label().to_string();
                let w = mode_w
                    .saturating_add(1)
                    .saturating_add(display_width(&lang_text));
                Some((
                    vec![
                        (mode_label.to_string(), body, K_MODE),
                        (" ".to_string(), body, None),
                        (lang_text, body, K_LANG),
                    ],
                    w,
                ))
            }
            DisplayMode::RecordOnly => None,
        },
        CaptionLocaleState::Applying { to } => {
            let p2 = format!("{}…", to.lang().label());
            match mode {
                DisplayMode::Translate => {
                    let p3 = format!("→{}", languages.target.label());
                    let w = mode_w
                        .saturating_add(1)
                        .saturating_add(display_width(&p2))
                        .saturating_add(display_width(&p3));
                    Some((
                        vec![
                            (mode_label.to_string(), body, K_MODE),
                            (" ".to_string(), body, None),
                            (p2, muted, K_LANG),
                            (p3, body, K_LANG),
                        ],
                        w,
                    ))
                }
                DisplayMode::Transcribe => {
                    let w = mode_w.saturating_add(1).saturating_add(display_width(&p2));
                    Some((
                        vec![
                            (mode_label.to_string(), body, K_MODE),
                            (" ".to_string(), body, None),
                            (p2, muted, K_LANG),
                        ],
                        w,
                    ))
                }
                DisplayMode::RecordOnly => None,
            }
        }
        CaptionLocaleState::NeedsRestart { to } | CaptionLocaleState::Failed { to, .. } => {
            let p2 = to.lang().label().to_string();
            match mode {
                DisplayMode::Translate => {
                    let p3 = format!("→{}", languages.target.label());
                    let w = mode_w
                        .saturating_add(1)
                        .saturating_add(display_width(&p2))
                        .saturating_add(display_width(&p3));
                    Some((
                        vec![
                            (mode_label.to_string(), body, K_MODE),
                            (" ".to_string(), body, None),
                            (p2, muted, K_LANG),
                            (p3, body, K_LANG),
                        ],
                        w,
                    ))
                }
                DisplayMode::Transcribe => {
                    let w = mode_w.saturating_add(1).saturating_add(display_width(&p2));
                    Some((
                        vec![
                            (mode_label.to_string(), body, K_MODE),
                            (" ".to_string(), body, None),
                            (p2, muted, K_LANG),
                        ],
                        w,
                    ))
                }
                DisplayMode::RecordOnly => None,
            }
        }
    }
}

/// Renders the outer status bar (U-3, MU-2, MU-3, U-L2, liveui M-7, review R-18):
/// - Left (only while recording): `●` (`recording`), `HH:MM:SS` (`body`), level meter(s) (`muted`),
///   session name (`muted`). With a mic track: `Them ▃▅▂ Me ▂▁▁`.
/// - Right: `mode [lang]` (`body`/`muted`) · optional mic state (MU-2) · optional `{n} in review`
///   (`muted`, R-18) · `cost` (`muted`).
/// - Shrinks in strict priority: language part FIRST (U-L2) -> `{n} in review` (R-18) -> session
///   name -> mic level -> system level -> cost -> mic label, always keeping `● HH:MM:SS` and `mode`.
/// - When `hit_map` is `Some` (Live tab, M-7), registers mode (`F3`), mic (`F9`), and language
///   (`F10`) hit targets while leaving review count and cost non-interactive.
#[allow(clippy::too_many_arguments)]
fn render_status_bar(
    area: Rect,
    recording: Option<&RecordingBadge>,
    mode: DisplayMode,
    languages: &LanguageStatus,
    mic_mode: MicMode,
    mic_captions: &MicCaptionsState,
    pending_reviews: usize,
    cost_text: &str,
    theme: Theme,
    hit_map: Option<&mut HitMap>,
    buf: &mut Buffer,
) {
    const K_MODE: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(3)));
    const K_MIC: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(9)));

    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();
    let rec_style = theme.recording();

    let mode_label = mode.label();
    let mode_w = display_width(mode_label);

    // MU-2: Mic mode label on the right (omitted when MicMode::Off).
    let mic_segment: Option<(&'static str, Style)> = match mic_mode {
        MicMode::Off => None,
        MicMode::Record => Some(("Mic record", body)),
        MicMode::Transcribe => {
            if mode == DisplayMode::RecordOnly {
                Some(("Mic transcribe", muted))
            } else {
                match mic_captions {
                    MicCaptionsState::Pending => Some(("Mic transcribe…", muted)),
                    MicCaptionsState::Failed(_) => Some(("Mic transcribe failed", danger)),
                    MicCaptionsState::On => Some(("Mic transcribe", body)),
                    MicCaptionsState::Off => Some(("Mic transcribe", muted)),
                }
            }
        }
    };

    let right_mode_only: HitStyledSpanLine = vec![(mode_label.to_string(), body, K_MODE)];
    let right_mode_only_w = mode_w;

    let mode_lang = build_mode_with_lang_spans(mode, languages, theme);
    let cost_w = display_width(cost_text);
    let review_label = (pending_reviews > 0).then(|| format!("{pending_reviews} in review"));
    let review_w = review_label.as_deref().map_or(0, display_width);

    type MeasuredSpans = (HitStyledSpanLine, usize);
    let (
        right_full_with_lang_review,
        right_full_with_lang,
        right_full_with_review,
        right_full,
        right_full_w,
        right_no_cost,
    ): (
        Option<MeasuredSpans>,
        Option<MeasuredSpans>,
        Option<MeasuredSpans>,
        HitStyledSpanLine,
        usize,
        Option<MeasuredSpans>,
    ) = if let Some((mic_label, mic_style)) = mic_segment {
        let mic_w = display_width(mic_label);
        let full_with_lang_review = review_label.as_ref().and_then(|rev| {
            mode_lang.as_ref().map(|(ml_spans, ml_w)| {
                let mut spans = ml_spans.clone();
                spans.push((" · ".to_string(), muted, None));
                spans.push((mic_label.to_string(), mic_style, K_MIC));
                spans.push((" · ".to_string(), muted, None));
                spans.push((rev.clone(), muted, None));
                spans.push((" · ".to_string(), muted, None));
                spans.push((cost_text.to_string(), muted, None));
                let w = ml_w
                    .saturating_add(3)
                    .saturating_add(mic_w)
                    .saturating_add(3)
                    .saturating_add(review_w)
                    .saturating_add(3)
                    .saturating_add(cost_w);
                (spans, w)
            })
        });
        let full_with_lang = mode_lang.map(|(mut ml_spans, ml_w)| {
            ml_spans.push((" · ".to_string(), muted, None));
            ml_spans.push((mic_label.to_string(), mic_style, K_MIC));
            ml_spans.push((" · ".to_string(), muted, None));
            ml_spans.push((cost_text.to_string(), muted, None));
            let w = ml_w
                .saturating_add(3)
                .saturating_add(mic_w)
                .saturating_add(3)
                .saturating_add(cost_w);
            (ml_spans, w)
        });
        let full_with_review = review_label.as_ref().map(|rev| {
            let spans = vec![
                (mode_label.to_string(), body, K_MODE),
                (" · ".to_string(), muted, None),
                (mic_label.to_string(), mic_style, K_MIC),
                (" · ".to_string(), muted, None),
                (rev.clone(), muted, None),
                (" · ".to_string(), muted, None),
                (cost_text.to_string(), muted, None),
            ];
            let w = mode_w
                .saturating_add(3)
                .saturating_add(mic_w)
                .saturating_add(3)
                .saturating_add(review_w)
                .saturating_add(3)
                .saturating_add(cost_w);
            (spans, w)
        });
        let full = vec![
            (mode_label.to_string(), body, K_MODE),
            (" · ".to_string(), muted, None),
            (mic_label.to_string(), mic_style, K_MIC),
            (" · ".to_string(), muted, None),
            (cost_text.to_string(), muted, None),
        ];
        let full_w = mode_w
            .saturating_add(3)
            .saturating_add(mic_w)
            .saturating_add(3)
            .saturating_add(cost_w);
        let no_cost = vec![
            (mode_label.to_string(), body, K_MODE),
            (" · ".to_string(), muted, None),
            (mic_label.to_string(), mic_style, K_MIC),
        ];
        let no_cost_w = mode_w.saturating_add(3).saturating_add(mic_w);
        (
            full_with_lang_review,
            full_with_lang,
            full_with_review,
            full,
            full_w,
            Some((no_cost, no_cost_w)),
        )
    } else {
        let full_with_lang_review = review_label.as_ref().and_then(|rev| {
            mode_lang.as_ref().map(|(ml_spans, ml_w)| {
                let mut spans = ml_spans.clone();
                spans.push((" · ".to_string(), muted, None));
                spans.push((rev.clone(), muted, None));
                spans.push((" · ".to_string(), muted, None));
                spans.push((cost_text.to_string(), muted, None));
                let w = ml_w
                    .saturating_add(3)
                    .saturating_add(review_w)
                    .saturating_add(3)
                    .saturating_add(cost_w);
                (spans, w)
            })
        });
        let full_with_lang = mode_lang.map(|(mut ml_spans, ml_w)| {
            ml_spans.push((" · ".to_string(), muted, None));
            ml_spans.push((cost_text.to_string(), muted, None));
            let w = ml_w.saturating_add(3).saturating_add(cost_w);
            (ml_spans, w)
        });
        let full_with_review = review_label.as_ref().map(|rev| {
            let spans = vec![
                (mode_label.to_string(), body, K_MODE),
                (" · ".to_string(), muted, None),
                (rev.clone(), muted, None),
                (" · ".to_string(), muted, None),
                (cost_text.to_string(), muted, None),
            ];
            let w = mode_w
                .saturating_add(3)
                .saturating_add(review_w)
                .saturating_add(3)
                .saturating_add(cost_w);
            (spans, w)
        });
        let full = vec![
            (mode_label.to_string(), body, K_MODE),
            (" · ".to_string(), muted, None),
            (cost_text.to_string(), muted, None),
        ];
        let full_w = mode_w.saturating_add(3).saturating_add(cost_w);
        (
            full_with_lang_review,
            full_with_lang,
            full_with_review,
            full,
            full_w,
            None,
        )
    };

    let Some(badge) = recording else {
        // Not recording: left side is empty; shrink right: lang FIRST -> review count -> cost -> mic -> mode.
        let (right_spans, right_w) = if let Some((ref flr_spans, flr_w)) =
            right_full_with_lang_review
                .as_ref()
                .filter(|(_, w)| *w <= width)
        {
            (flr_spans, *flr_w)
        } else if let Some((ref fr_spans, fr_w)) =
            right_full_with_review.as_ref().filter(|(_, w)| *w <= width)
        {
            (fr_spans, *fr_w)
        } else if review_label.is_none()
            && right_full_with_lang
                .as_ref()
                .is_some_and(|(_, w)| *w <= width)
        {
            let (ref fl_spans, fl_w) = right_full_with_lang.as_ref().expect("checked");
            (fl_spans, *fl_w)
        } else if right_full_w <= width {
            (&right_full, right_full_w)
        } else if let Some((ref nc_spans, nc_w)) = right_no_cost {
            if nc_w <= width {
                (nc_spans, nc_w)
            } else {
                (&right_mode_only, right_mode_only_w.min(width))
            }
        } else {
            (&right_mode_only, right_mode_only_w.min(width))
        };
        let rx = area.x.saturating_add(width.saturating_sub(right_w) as u16);
        render_hit_span_line_clipped(rx, area.y, right_w, right_spans, hit_map, buf);
        return;
    };

    let hms = format_elapsed_hms(badge.elapsed_ms);
    let level = format_level_meter(badge.level_bars);
    let core_w = 1usize.saturating_add(1).saturating_add(display_width(&hms)); // "● HH:MM:SS"
    let single_level_str = format!(" {level}");
    let single_level_w = display_width(&single_level_str);
    let dual_level_str = badge
        .mic_level_bars
        .map(|mb| format!(" Them {level} Me {}", format_level_meter(mb)));
    let dual_level_w = dual_level_str.as_deref().map(display_width);
    let name_w = display_width(&badge.name);

    let mut left_spans: StyledSpanLine = vec![
        ("●".to_string(), rec_style),
        (" ".to_string(), muted),
        (hms, body),
    ];

    let append_name = |left: &mut StyledSpanLine, used_left: usize, right_w: usize| {
        let spare = width.saturating_sub(used_left.saturating_add(1).saturating_add(right_w));
        if !badge.name.is_empty() && spare >= 2 {
            let name_budget = spare.saturating_sub(2);
            if name_w <= name_budget {
                left.push(("  ".to_string(), muted));
                left.push((badge.name.clone(), muted));
            } else if name_budget >= 2 {
                let trimmed = truncate_to_width(&badge.name, name_budget.saturating_sub(1));
                if !trimmed.is_empty() {
                    left.push(("  ".to_string(), muted));
                    left.push((format!("{trimmed}…"), muted));
                }
            }
        }
    };

    // Shrink order (U-L2 + R-18 + U-3 + MU-2 + MU-3):
    // language part FIRST -> review count -> session name -> mic level -> system level -> cost -> mic label;
    // always keep core & mode.
    let best_meter_w = dual_level_w.unwrap_or(single_level_w);
    let full_name_extra = if badge.name.is_empty() {
        0
    } else {
        2usize.saturating_add(name_w)
    };
    let full_left_w = core_w
        .saturating_add(best_meter_w)
        .saturating_add(full_name_extra);

    let (chosen_right, chosen_right_w): (&HitStyledSpanLine, usize) =
        if let Some((ref flr_spans, flr_w)) = right_full_with_lang_review
            .as_ref()
            .filter(|(_, w)| full_left_w.saturating_add(1).saturating_add(*w) <= width)
        {
            if let Some(ref dual_str) = dual_level_str {
                left_spans.push((dual_str.clone(), muted));
            } else {
                left_spans.push((single_level_str, muted));
            }
            if !badge.name.is_empty() {
                left_spans.push(("  ".to_string(), muted));
                left_spans.push((badge.name.clone(), muted));
            }
            (flr_spans, *flr_w)
        } else if review_label.is_none()
            && right_full_with_lang.as_ref().is_some_and(|(_, fl_w)| {
                full_left_w.saturating_add(1).saturating_add(*fl_w) <= width
            })
        {
            let (ref fl_spans, fl_w) = right_full_with_lang.as_ref().expect("checked");
            if let Some(ref dual_str) = dual_level_str {
                left_spans.push((dual_str.clone(), muted));
            } else {
                left_spans.push((single_level_str, muted));
            }
            if !badge.name.is_empty() {
                left_spans.push(("  ".to_string(), muted));
                left_spans.push((badge.name.clone(), muted));
            }
            (fl_spans, *fl_w)
        } else if let Some((ref fr_spans, fr_w)) =
            right_full_with_review.as_ref().filter(|(_, w)| {
                core_w
                    .saturating_add(best_meter_w)
                    .saturating_add(1)
                    .saturating_add(*w)
                    <= width
            })
        {
            if let Some(ref dual_str) = dual_level_str {
                left_spans.push((dual_str.clone(), muted));
            } else {
                left_spans.push((single_level_str, muted));
            }
            append_name(&mut left_spans, core_w.saturating_add(best_meter_w), *fr_w);
            (fr_spans, *fr_w)
        } else if let (Some(ref dual_str), Some(dual_w)) = (&dual_level_str, dual_level_w) {
            if core_w
                .saturating_add(dual_w)
                .saturating_add(1)
                .saturating_add(right_full_w)
                <= width
            {
                left_spans.push((dual_str.clone(), muted));
                append_name(&mut left_spans, core_w.saturating_add(dual_w), right_full_w);
                (&right_full, right_full_w)
            } else if core_w
                .saturating_add(single_level_w)
                .saturating_add(1)
                .saturating_add(right_full_w)
                <= width
            {
                // Dropped name & mic level; keep single system level + full right.
                left_spans.push((single_level_str, muted));
                (&right_full, right_full_w)
            } else if core_w.saturating_add(1).saturating_add(right_full_w) <= width {
                // Dropped name, mic level, and system level; keep full right.
                (&right_full, right_full_w)
            } else if let Some((ref nc_spans, nc_w)) = right_no_cost {
                if core_w.saturating_add(1).saturating_add(nc_w) <= width {
                    // Dropped cost; keep mode · mic.
                    (nc_spans, nc_w)
                } else {
                    (&right_mode_only, right_mode_only_w.min(width))
                }
            } else {
                (&right_mode_only, right_mode_only_w.min(width))
            }
        } else if core_w
            .saturating_add(single_level_w)
            .saturating_add(1)
            .saturating_add(right_full_w)
            <= width
        {
            left_spans.push((single_level_str, muted));
            append_name(
                &mut left_spans,
                core_w.saturating_add(single_level_w),
                right_full_w,
            );
            (&right_full, right_full_w)
        } else if core_w.saturating_add(1).saturating_add(right_full_w) <= width {
            (&right_full, right_full_w)
        } else if let Some((ref nc_spans, nc_w)) = right_no_cost {
            if core_w.saturating_add(1).saturating_add(nc_w) <= width {
                (nc_spans, nc_w)
            } else {
                (&right_mode_only, right_mode_only_w.min(width))
            }
        } else {
            (&right_mode_only, right_mode_only_w.min(width))
        };

    let left_budget = width.saturating_sub(chosen_right_w.saturating_add(1));
    if left_budget > 0 {
        render_span_line_clipped(area.x, area.y, left_budget, &left_spans, buf);
    }
    let rx = area
        .x
        .saturating_add(width.saturating_sub(chosen_right_w) as u16);
    render_hit_span_line_clipped(rx, area.y, chosen_right_w, chosen_right, hit_map, buf);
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

fn build_lang_panel_lines(
    panel: &LangPanelState,
    installed: &[CaptionLocale],
    width: usize,
    theme: Theme,
) -> (Vec<StyledSpanLine>, &'static [HintSegment]) {
    const K_UP: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Up));
    const K_DOWN: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Down));
    const K_LEFT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Left));
    const K_RIGHT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Right));
    const K_ENTER: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Enter));
    const K_ESC: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Esc));

    if width == 0 {
        return (Vec::new(), &[]);
    }

    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let rule = theme.rule();

    let mut out: Vec<StyledSpanLine> = Vec::new();
    out.push(vec![("─".repeat(width), rule)]);

    let caption_val = panel.selected_caption.map_or("-", CaptionLocale::label);
    let caption_style = if panel.selected_row == LangPanelRow::Caption {
        primary_bold
    } else {
        body
    };
    out.push(vec![
        ("Caption language   ".to_string(), muted),
        (caption_val.to_string(), caption_style),
    ]);

    let target_style = if panel.selected_row == LangPanelRow::Target {
        primary_bold
    } else {
        body
    };
    out.push(vec![
        ("Translate to       ".to_string(), muted),
        (panel.selected_target.label().to_string(), target_style),
    ]);

    if installed.len() <= 1 {
        for line in wrap_text(
            "Other languages appear after you install their speech language pack in Windows Settings",
            width,
        ) {
            out.push(vec![(line, muted)]);
        }
    }

    out.push(Vec::new());

    let hint_candidates: &[&[HintSegment]] = &[
        &[
            ("↑", true, K_UP),
            ("↓", true, K_DOWN),
            (" Move · ", false, None),
            ("←", true, K_LEFT),
            ("→", true, K_RIGHT),
            (" Change · ", false, None),
            ("Enter", true, K_ENTER),
            (" Apply", false, K_ENTER),
            (" · ", false, None),
            ("Esc", true, K_ESC),
            (" Close", false, K_ESC),
        ],
        &[
            ("↑", true, K_UP),
            ("↓", true, K_DOWN),
            ("←", true, K_LEFT),
            ("→", true, K_RIGHT),
            (" · ", false, None),
            ("Enter", true, K_ENTER),
            (" Apply", false, K_ENTER),
            (" · ", false, None),
            ("Esc", true, K_ESC),
            (" Close", false, K_ESC),
        ],
        &[
            ("Enter", true, K_ENTER),
            (" Apply", false, K_ENTER),
            (" · ", false, None),
            ("Esc", true, K_ESC),
            (" Close", false, K_ESC),
        ],
        &[
            ("Enter", true, K_ENTER),
            (" · ", false, None),
            ("Esc", true, K_ESC),
        ],
    ];
    let chosen = hint_candidates
        .iter()
        .copied()
        .find(|segs| border_hint_segments_width(segs) <= width)
        .unwrap_or(hint_candidates[hint_candidates.len() - 1]);
    out.push(border_hint_segments_to_spans(chosen, theme));

    (out, chosen)
}

fn build_reply_lines(
    replies: &[(String, Option<String>)],
    copied_index: Option<usize>,
    width: usize,
    theme: Theme,
) -> Vec<(StyledSpanLine, Option<usize>)> {
    if width == 0 {
        return Vec::new();
    }

    let mut out: Vec<(StyledSpanLine, Option<usize>)> = Vec::new();
    let primary = theme.primary();
    let muted = theme.muted();
    let rule = theme.rule();

    // Single horizontal divider spanning the inner padded width.
    out.push((vec![("─".repeat(width), rule)], None));

    let content_width = width.saturating_sub(2).max(1);
    let copied_suffix_w = 1usize.saturating_add(display_width(COPIED_LABEL));

    for (idx, (text, gloss)) in replies.iter().enumerate() {
        let is_copied = copied_index == Some(idx);
        let text_wrapped = wrap_text(text, content_width);
        let prefix = format!("{} ", idx + 1);
        let total_text_lines = text_wrapped.len();
        let mut copied_placed = false;

        if total_text_lines == 0 {
            let mut spans = vec![(prefix, muted)];
            if is_copied {
                spans.push((COPIED_LABEL.to_string(), muted));
            }
            out.push((spans, Some(idx)));
        } else {
            for (line_idx, line) in text_wrapped.into_iter().enumerate() {
                let lead = if line_idx == 0 {
                    prefix.clone()
                } else {
                    "  ".to_string()
                };
                let is_last = line_idx + 1 == total_text_lines;
                let line_w = display_width(&line);
                let mut spans = vec![(lead, muted), (line, primary)];
                if is_copied && is_last && line_w.saturating_add(copied_suffix_w) <= content_width {
                    spans.push((format!(" {COPIED_LABEL}"), muted));
                    copied_placed = true;
                }
                out.push((spans, Some(idx)));
            }
            if is_copied && !copied_placed {
                out.push((
                    vec![("  ".to_string(), muted), (COPIED_LABEL.to_string(), muted)],
                    Some(idx),
                ));
            }
        }

        if let Some(gloss_text) = gloss {
            let gloss_wrapped = wrap_text(gloss_text, content_width);
            for line in gloss_wrapped {
                out.push((vec![("  ".to_string(), muted), (line, muted)], Some(idx)));
            }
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

/// R3b footer used only in frameless narrow mode (`width < 40` or `height < 10`).
#[allow(clippy::too_many_arguments)]
fn render_frameless_footer(
    area: Rect,
    cost_text: &str,
    display_mode: DisplayMode,
    lang_panel_open: bool,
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

    let available_for_hint = width.saturating_sub(cost_w.saturating_add(1));
    if available_for_hint == 0 {
        return;
    }

    if reply_generating && !lang_panel_open {
        let candidates: &[&[(&str, bool)]] = &[
            &[("Suggesting… · ", false), ("q", true), (" Quit", false)],
            &[("Suggesting…", false)],
        ];
        let spinner_prefix_w = 2usize;
        if let Some(segments) = candidates.iter().copied().find(|segs| {
            spinner_prefix_w.saturating_add(hint_segments_width(segs)) <= available_for_hint
        }) {
            let label_w = hint_segments_width(segments);
            let total_w = spinner_prefix_w.saturating_add(label_w);
            let hint_x = area.x.saturating_add(width.saturating_sub(total_w) as u16);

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
            let throbber = Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            let sym = throbber.to_symbol_span(throbber_state);
            let combined = format!("{}Suggesting…", sym.content);
            let truncated = truncate_to_width(&combined, available_for_hint);
            let trunc_w = display_width(&truncated);
            if trunc_w > 0 && cost_w.saturating_add(1).saturating_add(trunc_w) <= width {
                let hint_x = area.x.saturating_add(width.saturating_sub(trunc_w) as u16);
                buf.set_stringn(hint_x, area.y, &truncated, trunc_w, muted);
            }
        }
        return;
    }

    let candidates: &[&[(&str, bool)]] = if lang_panel_open {
        &[
            &[
                ("Enter", true),
                (" Apply · ", false),
                ("Esc", true),
                (" Close", false),
            ],
            &[("Enter", true), (" · ", false), ("Esc", true)],
        ]
    } else if reply_open {
        &[
            &[
                ("1-3", true),
                (" Copy · ", false),
                ("Enter", true),
                (" Retry · ", false),
                ("Esc", true),
                (" Close", false),
            ],
            &[
                ("1-3", true),
                (" Copy · ", false),
                ("Enter", true),
                (" · ", false),
                ("Esc", true),
            ],
            &[("1-3", true), (" · ", false), ("Esc", true)],
        ]
    } else if display_mode == DisplayMode::RecordOnly {
        &[
            &[
                ("F2", true),
                (" Record · ", false),
                ("q", true),
                (" Quit", false),
            ],
            &[("q", true), (" Quit", false)],
        ]
    } else {
        &[
            &[
                ("Enter", true),
                (" Reply · ", false),
                ("q", true),
                (" Quit", false),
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

fn render_dialogue_history<R: CurrentSentenceRenderer>(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    let viewport_h = usize::from(text_area.height);
    let row_count = state.rows().len();
    let theme = state.theme();
    let item_w = dialogue_item_width(width);
    let item_w_u16 = item_w as u16;

    // MU-4: Highlight (`primary_bold`) goes ONLY to the last Them/Unknown/None entry.
    // Chronological order is strictly preserved: trailing Me entries stay below it.
    let highlight_idx = state
        .rows()
        .iter()
        .rposition(|r| r.speaker != Some(Speaker::Me));

    let mut before_lines: Vec<PositionedLine> = Vec::new();
    let before_end_idx = highlight_idx.unwrap_or(row_count);
    for (idx, row) in state.rows()[..before_end_idx].iter().enumerate() {
        if idx > 0 {
            before_lines.push(PositionedLine {
                text: String::new(),
                x_offset: 0,
                style: Style::default(),
            });
        }
        before_lines.extend(build_dialogue_row_lines(row, width, item_w, theme));
    }
    if highlight_idx.is_some() && before_end_idx > 0 {
        before_lines.push(PositionedLine {
            text: String::new(),
            x_offset: 0,
            style: Style::default(),
        });
    }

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

    let mut after_lines: Vec<PositionedLine> = Vec::new();
    if let Some(hi) = highlight_idx {
        for row in &state.rows()[hi + 1..] {
            after_lines.push(PositionedLine {
                text: String::new(),
                x_offset: 0,
                style: Style::default(),
            });
            after_lines.extend(build_dialogue_row_lines(row, width, item_w, theme));
        }
    }

    let before_h = before_lines.len();
    let cur_end_h = before_h.saturating_add(current_h);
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
        for (offset, line) in before_lines[scroll_top..seg_end].iter().enumerate() {
            if !line.text.is_empty() && line.x_offset < width {
                let y = y_base.saturating_add(offset as u16);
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
        for (offset, line) in after_lines[after_start..after_end].iter().enumerate() {
            if !line.text.is_empty() && line.x_offset < width {
                let y = y_base
                    .saturating_add(y_start_offset as u16)
                    .saturating_add(offset as u16);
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

    if !state.is_following() && total_lines > viewport_h {
        render_scrollbar(sb_area, total_lines, viewport_h, scroll_top, theme, buf);
    }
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

    // MU-4: Switch to dialogue layout ONLY when at least one row has `speaker.is_some()`.
    // When all rows have `speaker == None`, the render path below is 100% unchanged.
    if state.rows().iter().any(|r| r.speaker.is_some()) {
        render_dialogue_history(text_area, sb_area, state, current_renderer, buf);
        return;
    }

    let theme = state.theme();

    let mut past_lines: Vec<(String, Style)> = Vec::new();
    for row in &state.rows()[..row_count - 1] {
        let entry_lines = build_past_entry_lines(row, width, theme);
        past_lines.extend(entry_lines);
        past_lines.push((String::new(), Style::default()));
    }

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
            speaker: None,
            lang: None,
        }
    }

    fn sample_replies() -> ReplyOutput {
        ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_text: "How are you?".to_string(),
                target_gloss: Some("어떻게 지내?".to_string()),
                replies: vec![
                    ReplyPair {
                        text: "Doing great, thanks!".to_string(),
                        gloss: Some("잘 지내, 고마워!".to_string()),
                    },
                    ReplyPair {
                        text: "Pretty busy this week.".to_string(),
                        gloss: Some("이번 주는 좀 바빠.".to_string()),
                    },
                    ReplyPair {
                        text: "Not bad at all.".to_string(),
                        gloss: Some("전혀 나쁘지 않아.".to_string()),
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

    fn assert_row_is_completely_blank(buf: &Buffer, y: u16) {
        for x in 0..buf.area.width {
            assert_eq!(
                buf[(x, y)].symbol(),
                " ",
                "expected blank row y={y}, found {:?} at x={x}",
                buf[(x, y)].symbol()
            );
        }
    }

    #[test]
    fn renders_empty_state_with_frame_tabs_hints_and_status() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let buf = render_to_buffer(&mut st, 80, 10);
        assert_plain_fg_and_no_bg(&buf);
        let text = buffer_to_text(&buf);
        assert!(text.contains("╭ Live · Sessions "));
        assert!(text.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"));
        assert!(text.contains("Translate · Today $0.00"));
    }

    #[test]
    fn renders_all_four_entry_states_and_current_bold_emphasis() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence without translation",
            None,
            EntryState::Open,
        )));
        let buf_open = render_to_buffer(&mut st, 80, 10);
        let text_open = buffer_to_text(&buf_open);
        assert!(text_open.contains("Open sentence without translation"));
        assert!(!text_open.contains("Translation failed"));

        // Framed 80x10: top@0, content rows 1..=7, bottom border@8, status@9; text at x=2 -> ko@6, en@7.
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence translating",
            Some("번역 중인 문장"),
            EntryState::Translating,
        )));
        let buf_part = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&buf_part).contains("번역 중인 문장"));
        assert!(buf_part[(2, 6)].modifier.contains(Modifier::BOLD));
        assert!(!buf_part[(2, 6)].modifier.contains(Modifier::DIM));
        assert!(buf_part[(2, 7)].modifier.contains(Modifier::DIM));

        // Framed 80x24: Live pane has 13 rows (above stacked Notes pane) so all 4 entries (11 lines) fit.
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
        let buf_done = render_to_buffer(&mut st, 80, 24);
        assert_plain_fg_and_no_bg(&buf_done);
        let row_of = |buf: &Buffer, needle: &str| -> u16 {
            (0..buf.area.height)
                .find(|&y| find_substr_x(buf, y, needle).is_some())
                .unwrap_or_else(|| panic!("missing row for {needle:?}:\n{}", buffer_to_text(buf)))
        };
        let y_past_done = row_of(&buf_done, "지난 완료.");
        let y_past_part = row_of(&buf_done, "지난 중간 번역.");
        let y_failed = row_of(&buf_done, "Failed source.");
        let y_cur_ko = row_of(&buf_done, "현재 완료 문장.");
        let y_cur_en = row_of(&buf_done, "Current finished.");
        assert!(!buf_done[(2, y_past_done)].modifier.contains(Modifier::BOLD));
        assert!(!buf_done[(2, y_past_done)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(2, y_past_part)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(2, y_failed)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(2, y_cur_ko)].modifier.contains(Modifier::BOLD));
        assert!(buf_done[(2, y_cur_en)].modifier.contains(Modifier::DIM));

        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            5,
            "Current failed source.",
            None,
            EntryState::Failed,
        )));
        let buf_cur_fail = render_to_buffer(&mut st, 80, 24);
        let y_cur_fail = row_of(&buf_cur_fail, "Current failed source.");
        assert!(buf_cur_fail[(2, y_cur_fail)]
            .modifier
            .contains(Modifier::DIM));
        assert!(!buf_cur_fail[(2, y_cur_fail)]
            .modifier
            .contains(Modifier::BOLD));
    }

    #[test]
    fn renders_all_three_source_statuses_and_notice() {
        let mut st = TuiState::new(UtcOffset::UTC);

        st.apply_update(UiUpdate::Source(SourceStatus::Starting));
        let b1 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b1).contains("Connecting to Live Captions…"));

        st.apply_update(UiUpdate::Source(SourceStatus::Lost {
            reason: "closed".to_string(),
        }));
        let b2 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b2).contains("Live Captions disconnected. Reconnecting…"));

        // Framed 80x10 -> alert at last interior row y=7, x=2
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "missing".to_string(),
        }));
        let b3 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b3).contains("Live Captions unavailable: missing"));
        assert_eq!(b3[(2, 7)].fg, Color::Red);

        st.apply_update(UiUpdate::Source(SourceStatus::Ready));
        st.apply_update(UiUpdate::Notice("Config file warning".to_string()));
        let b4 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b4).contains("Config file warning"));
        assert_eq!(b4[(2, 7)].fg, Color::Reset);
    }

    #[test]
    fn renders_all_five_reply_states_and_copied_indicator() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));

        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let b_idle = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_idle).contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"));

        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: "partial".to_string(),
        }));
        let b_gen = render_to_buffer(&mut st, 80, 20);
        assert_plain_fg_and_no_bg(&b_gen);
        let t_gen = buffer_to_text(&b_gen);
        assert!(t_gen.contains("Suggesting…"));
        assert!(BRAILLE_SIX.symbols.iter().any(|sym| t_gen.contains(sym)));

        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
        let b_struct = render_to_buffer(&mut st, 80, 20);
        assert_plain_fg_and_no_bg(&b_struct);
        let t_struct = buffer_to_text(&b_struct);
        assert!(t_struct.contains("────"));
        assert!(t_struct.contains("1 Doing great, thanks!"));
        assert!(t_struct.contains("잘 지내, 고마워!"));
        assert!(t_struct.contains("1-3 Copy · Enter Retry · Esc Close"));

        let now = Instant::now();
        let _ = st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), now);
        let b_copied = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_copied).contains("Doing great, thanks! Copied"));

        st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
            raw: "Not enough context yet.".to_string(),
            parsed: None,
            usage: Usage::default(),
        })));
        let b_raw = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_raw).contains("Not enough context yet."));

        // Framed 80x20 -> alert at bottom of Live pane in danger red.
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "No recent captions.".to_string(),
        }));
        let b_fail = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_fail).contains("Error: No recent captions."));
        let fail_y = (0..b_fail.area.height)
            .find(|&y| find_substr_x(&b_fail, y, "Error: No recent captions.").is_some())
            .expect("error alert row");
        assert_eq!(b_fail[(2, fail_y)].fg, Color::Red);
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
                    text.contains("Today $0.05"),
                    "cost missing at {width}x{height}:\n{text}"
                );
            }
        }

        // Narrow frameless fallback (< 40 cols) preserves cost and shrinks hints.
        let narrow = render_to_buffer(&mut st, 18, 10);
        assert!(buffer_to_text(&narrow).contains("Today $0.05"));

        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let w24_idle = render_to_buffer(&mut st, 24, 10);
        let w24_text = buffer_to_text(&w24_idle);
        assert!(w24_text.contains("Today $0.05"));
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
            assert_eq!(display_width(sym), 1);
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

        // Framed mode (40x10 and 80x10): spinner + "Suggesting… · q Quit" in bottom border y=8.
        for width in [40u16, 80u16] {
            let buf = render_to_buffer(&mut st, width, 10);
            assert_plain_fg_and_no_bg(&buf);

            let border_y = 8u16;
            let text = buffer_to_text(&buf);
            let sym0 = BRAILLE_SIX.symbols[0];
            let expected = format!("{sym0} Suggesting… · q Quit");
            assert!(
                text.contains(&expected),
                "expected {expected:?} at width={width}, got:\n{text}"
            );

            let spinner_x = find_substr_x(&buf, border_y, sym0).expect("spinner in bottom border");
            assert!(buf[(spinner_x, border_y)].modifier.contains(Modifier::DIM));
            assert_eq!(buf[(spinner_x, border_y)].fg, Color::Reset);
            assert_eq!(buf[(spinner_x + 1, border_y)].symbol(), " ");
            assert_eq!(buf[(spinner_x + 2, border_y)].symbol(), "S");
        }

        let later = Instant::now() + std::time::Duration::from_millis(120);
        assert!(st.tick(later));
        let buf_next = render_to_buffer(&mut st, 80, 10);
        let expected_next = format!("{} Suggesting… · q Quit", BRAILLE_SIX.symbols[1]);
        assert!(buffer_to_text(&buf_next).contains(&expected_next));
    }

    #[test]
    fn renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column() {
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
            let height = 14u16;
            // Framed: top@0, content rows 1..=11, bottom@12, status@13;
            // at w >= 102 (inner_w >= 100, L-2) side-by-side places Live scrollbar left of divider.
            let inner_w = width - 2;
            let sb_col = if inner_w >= 100 {
                let notes_box_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
                1 + inner_w - notes_box_w - 2
            } else {
                width - 2
            };
            let mut st = TuiState::new(UtcOffset::UTC);
            st.apply_update(UiUpdate::HistoryLoaded(entries.clone()));

            // (a) Following mode: inner left pad (x=1) and scrollbar col (x=W-2) are blank.
            let buf_follow = render_to_buffer(&mut st, width, height);
            assert_plain_fg_and_no_bg(&buf_follow);
            for y in 1..=(height - 3) {
                assert_eq!(buf_follow[(1, y)].symbol(), " ");
                assert_eq!(buf_follow[(sb_col, y)].symbol(), " ");
            }

            // (b) Scroll to top -> thumb visible at top of content (y=1).
            let now = Instant::now();
            for _ in 0..10 {
                let _ = st.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), now);
            }
            assert!(!st.is_following());
            let buf_top = render_to_buffer(&mut st, width, height);
            assert_plain_fg_and_no_bg(&buf_top);

            let top_thumb_rows: Vec<u16> = (1..=(height - 3))
                .filter(|&y| buf_top[(sb_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(!top_thumb_rows.is_empty());
            assert_eq!(top_thumb_rows[0], 1);

            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            let buf_mid = render_to_buffer(&mut st, width, height);
            let mid_thumb_rows: Vec<u16> = (1..=(height - 3))
                .filter(|&y| buf_mid[(sb_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(!mid_thumb_rows.is_empty());
            assert!(mid_thumb_rows[0] > top_thumb_rows[0]);

            // (c) End returns to follow mode -> scrollbar disappears.
            let _ = st.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), now);
            assert!(st.is_following());
            let buf_end = render_to_buffer(&mut st, width, height);
            for y in 1..=(height - 3) {
                assert_eq!(buf_end[(sb_col, y)].symbol(), " ");
            }
        }

        // (d) Framed 80x10 passes inner content width (80 - 4 = 76) and theme to CurrentSentenceRenderer.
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
                assert_eq!(area.x, 2);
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
        assert_eq!(cap.seen_width.get(), 76);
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
            st.set_recording_badge(Some(RecordingBadge {
                name: "Meeting-1125".to_string(),
                elapsed_ms: 754_000,
                level_bars: [0.3, 0.7, 0.2],
                mic_level_bars: None,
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
                reason: "missing".to_string(),
            }));

            let buf = render_to_buffer(&mut st, 80, 20);
            assert_no_dim_and_no_bg(&buf);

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

            // Top frame border & tabs (U-1, U-2)
            assert_eq!(buf[(0, 0)].symbol(), "╭");
            assert_eq!(buf[(0, 0)].fg, rule_fg);
            let x_live_tab = find_substr_x(&buf, 0, "Live").expect("live tab");
            assert_eq!(buf[(x_live_tab, 0)].fg, primary_fg);
            assert!(buf[(x_live_tab, 0)].modifier.contains(Modifier::BOLD));
            let x_sess_tab = find_substr_x(&buf, 0, "Sessions").expect("sessions tab");
            assert_eq!(buf[(x_sess_tab, 0)].fg, muted_fg);

            // Current Korean = primary + BOLD, Past Done = body, English = muted
            let (x, y) = find_row("현재 문장.");
            assert_eq!(buf[(x, y)].fg, primary_fg);
            assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));

            let (x, y) = find_row("지난 문장.");
            assert_eq!(buf[(x, y)].fg, body_fg);
            assert!(!buf[(x, y)].modifier.contains(Modifier::BOLD));

            let (x, y) = find_row("Current one.");
            assert_eq!(buf[(x, y)].fg, muted_fg);

            // Reply divider = rule; Reply number = muted; Reply En = primary (no bold); Copied/Ko = muted
            let (x, y) = find_row("────");
            assert_eq!(buf[(x, y)].fg, rule_fg);

            let (x_num, y_rep) = find_row("1 Doing great, thanks!");
            assert_eq!(buf[(x_num, y_rep)].fg, muted_fg);
            let (x_en, _) = find_row("Doing great, thanks!");
            assert_eq!(buf[(x_en, y_rep)].fg, primary_fg);
            assert!(!buf[(x_en, y_rep)].modifier.contains(Modifier::BOLD));
            let (x_cop, _) = find_row("Copied");
            assert_eq!(buf[(x_cop, y_rep)].fg, muted_fg);
            let (x_rko, y_rko) = find_row("잘 지내, 고마워!");
            assert_eq!(buf[(x_rko, y_rko)].fg, muted_fg);

            // Error alert = danger
            let (x_err, y_err) = find_row("Live Captions unavailable");
            assert_eq!(buf[(x_err, y_err)].fg, danger_fg);

            // Bottom border hints (y=18): keys = body, desc = muted
            let x_enter = find_substr_x(&buf, 18, "Enter").expect("Enter key");
            assert_eq!(buf[(x_enter, 18)].fg, body_fg);
            let x_desc = find_substr_x(&buf, 18, "Close").expect("desc");
            assert_eq!(buf[(x_desc, 18)].fg, muted_fg);

            // Outer status bar (y=19): ● = recording (= danger), mode = body, cost & name = muted
            let x_dot = find_substr_x(&buf, 19, "●").expect("recording dot");
            assert_eq!(buf[(x_dot, 19)].fg, danger_fg);
            let x_name = find_substr_x(&buf, 19, "Meeting-1125").expect("session name");
            assert_eq!(buf[(x_name, 19)].fg, muted_fg);
            let x_mode = find_substr_x(&buf, 19, "Translate").expect("mode");
            assert_eq!(buf[(x_mode, 19)].fg, body_fg);
            let x_cost = find_substr_x(&buf, 19, "Today $0.03").expect("cost");
            assert_eq!(buf[(x_cost, 19)].fg, muted_fg);

            // Scrollbar thumb = rule at x = 78 inside frame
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
            let _ = render_to_buffer(&mut st, 80, 12);
            let _ = st.handle_key(
                KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                Instant::now(),
            );
            let buf_sb = render_to_buffer(&mut st, 80, 12);
            assert_no_dim_and_no_bg(&buf_sb);
            let thumb_y = (1..=9u16)
                .find(|&row| buf_sb[(78, row)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .expect("scrollbar thumb visible");
            assert_eq!(buf_sb[(78, thumb_y)].fg, rule_fg);
        }
    }

    #[test]
    fn frameless_narrow_layout_keeps_spacer_at_height_8_and_omits_at_height_7() {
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

        // Height 8 (< 10 -> frameless R3b fallback) has blank spacer row at y=6 above footer@7.
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.apply_update(UiUpdate::HistoryLoaded(many.clone()));
        let buf8 = render_to_buffer(&mut st, 80, 8);
        assert_row_is_completely_blank(&buf8, 6);
        assert!(find_substr_x(&buf8, 7, "Today $0.00").is_some());
        assert_ne!(buf8[(0, 0)].symbol(), "╭");

        // Height 7 (< 8 -> frameless without spacer): last history line directly above footer@6.
        let mut st7 = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st7.apply_update(UiUpdate::HistoryLoaded(many));
        let buf7 = render_to_buffer(&mut st7, 80, 7);
        assert!(find_substr_x(&buf7, 5, "Caption line 12.").is_some());
        assert!(find_substr_x(&buf7, 6, "Today $0.00").is_some());
    }

    #[test]
    fn s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic() {
        let sizes: [(u16, u16, bool); 5] = [
            (120, 40, true),
            (80, 24, true),
            (60, 16, true),
            (40, 10, true),
            (39, 9, false),
        ];

        for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.apply_update(UiUpdate::Stats(StatsSnapshot {
                today_usd: 0.03,
                partial_translation_on: true,
                ..StatsSnapshot::default()
            }));
            st.set_display_mode(DisplayMode::Transcribe);
            st.set_recording_badge(Some(RecordingBadge {
                name: "Meeting-1125".to_string(),
                elapsed_ms: 754_000,
                level_bars: [0.3, 0.6, 0.2],
                mic_level_bars: None,
            }));
            st.apply_update(UiUpdate::HistoryLoaded(vec![
                mk_entry(
                    1,
                    "VeryLongUnbrokenToken1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                    Some("아주긴한글문장이틀안쪽여백을침범하지않고접히는지확인합니다"),
                    EntryState::Done,
                ),
                mk_entry(2, "Latest line.", Some("최신 문장."), EntryState::Done),
            ]));

            for (w, h, expect_framed) in sizes {
                let buf = render_to_buffer(&mut st, w, h);
                assert_no_background_colors(&buf);
                if matches!(theme, Theme::Dark | Theme::Light) {
                    assert_no_dim_and_no_bg(&buf);
                }

                let text = buffer_to_text(&buf);
                if expect_framed {
                    assert_eq!(buf[(0, 0)].symbol(), "╭", "expected frame at {w}x{h}");
                    assert_eq!(buf[(w - 1, 0)].symbol(), "╮");
                    assert_eq!(buf[(0, h - 2)].symbol(), "╰");
                    assert_eq!(buf[(w - 1, h - 2)].symbol(), "╯");
                    // Outer status bar left/right 1-cell padding and content
                    assert_eq!(buf[(0, h - 1)].symbol(), " ");
                    assert_eq!(buf[(w - 1, h - 1)].symbol(), " ");
                    assert!(text.contains("Live"));
                    assert!(text.contains("Sessions"));
                    assert!(!text.contains("Playback"), "player closed -> tab hidden");
                    assert!(text.contains("● 00:12:34"));
                    assert!(text.contains("Transcribe"));
                } else {
                    // 39x9 narrow fallback: NO frame, NO tabs, falls back to R3b layout.
                    assert_ne!(buf[(0, 0)].symbol(), "╭", "39x9 must not draw frame");
                    assert!(!text.contains("Live · Sessions"));
                    assert!(text.contains("Today $0.03"));
                    // 39x9 still has blank row above footer (height 9 >= 8)
                    assert_row_is_completely_blank(&buf, h - 2);
                }
            }

            // Extreme narrow widths 0..=4 never panic.
            for w in 0..=4u16 {
                let _ = render_to_buffer(&mut st, w, 6);
            }
        }
    }

    #[test]
    fn s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority() {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.03,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.set_display_mode(DisplayMode::RecordOnly);
        st.set_recording_badge(Some(RecordingBadge {
            name: "VeryLongSessionName-20261125-WeeklyMeeting".to_string(),
            elapsed_ms: 754_000,
            level_bars: [0.3, 0.7, 0.2],
            mic_level_bars: None,
        }));

        // Player closed -> Live · Sessions · Settings.
        let buf_closed = render_to_buffer(&mut st, 80, 12);
        let top_closed = buffer_to_text(&buf_closed)
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        assert!(top_closed.contains("Live · Sessions · Settings"));
        assert!(!top_closed.contains("Playback"));

        // Player open -> Playback tab shown, switching to Sessions highlights Sessions tab.
        st.set_player_open(true);
        st.set_active_tab(ActiveTab::Sessions);
        let buf_open = render_to_buffer(&mut st, 80, 12);
        let top_open = buffer_to_text(&buf_open)
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        assert!(top_open.contains("Live · Sessions · Playback · Settings"));
        let x_sess = find_substr_x(&buf_open, 0, "Sessions").expect("sessions tab");
        assert!(buf_open[(x_sess, 0)].modifier.contains(Modifier::BOLD));

        // Status bar at wide 80 keeps name, level, mode, cost.
        let s80 = buffer_to_text(&buf_open)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        assert!(s80.contains("● 00:12:34"));
        assert!(s80.contains("▃▆▂"));
        assert!(s80.contains("VeryLongSessionName"));
        assert!(s80.contains("Record only · Today $0.03"));

        // Status bar at 44 cols (avail 42): core(10)+level(4)+1+mode_cost(25)=40 <= 42 -> drops/trims long name first,
        // keeps level, mode, cost, and recording core!
        let buf44 = render_to_buffer(&mut st, 44, 10);
        let s44 = buffer_to_text(&buf44)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        assert!(s44.contains("● 00:12:34"));
        assert!(s44.contains("▃▆▂"));
        assert!(s44.contains("Record only · Today $0.03"));
        assert!(!s44.contains("WeeklyMeeting"));

        // Status bar at 40 cols (avail 38): core(10)+1+mode_cost(25)=36 <= 38 -> drops level, keeps core + mode + cost.
        let buf40 = render_to_buffer(&mut st, 40, 10);
        let s40 = buffer_to_text(&buf40)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        assert!(s40.contains("● 00:12:34"));
        assert!(!s40.contains("▃▆▂"));
        assert!(s40.contains("Record only · Today $0.03"));

        // Idle (not recording): left side of status bar is blank, right side shows mode · cost.
        st.set_recording_badge(None);
        let buf_idle = render_to_buffer(&mut st, 60, 12);
        let s_idle = buffer_to_text(&buf_idle)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        assert!(!s_idle.contains('●'));
        assert!(s_idle.contains("Record only · Today $0.03"));
    }

    #[test]
    fn u7_sessions_screen_renders_path_empty_state_rows_recording_dot_and_selected_bg() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::{SessionBackend, SessionCommand};

        // 1. Empty state shows the exact U-7 message and middle-truncated path.
        let mut empty_st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        empty_st.set_sessions_dir_display(
            "C:\\Users\\very_long_username_for_test\\Documents\\RTT\\SessionsFolder",
        );
        empty_st.set_active_tab(ActiveTab::Sessions);
        let empty_buf = render_to_buffer(&mut empty_st, 50, 12);
        let empty_text = buffer_to_text(&empty_buf);
        assert!(
            empty_text.contains("No sessions · F2 Record · F7 Open file"),
            "missing empty message:\n{empty_text}"
        );
        assert!(
            empty_text.contains('…'),
            "expected middle-truncated path:\n{empty_text}"
        );

        // 2. Populated state from FakeSessionBackend across all 3 themes.
        for (theme, sel_bg) in [
            (Theme::Dark, Some(Color::Rgb(0x37, 0x37, 0x3d))),
            (Theme::Light, Some(Color::Rgb(0xe4, 0xe4, 0xe4))),
            (Theme::Plain, None),
        ] {
            let mut backend = FakeSessionBackend::new_demo();
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.set_sessions_dir_display("C:\\Users\\demo\\Documents\\RTT");
            let _ = st.apply_session_updates(backend.snapshot());
            // Start recording so first row gets `●` indicator.
            let _ = st.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));
            st.set_active_tab(ActiveTab::Sessions);

            let buf = render_to_buffer(&mut st, 90, 16);
            let text = buffer_to_text(&buf);
            assert!(
                text.contains("C:\\Users\\demo\\Documents\\RTT"),
                "screen:\n{text}"
            );
            assert!(text.contains("● "), "expected recording dot:\n{text}");
            assert!(text.contains("Weekly product meeting"), "screen:\n{text}");
            assert!(text.contains("5 lines"), "screen:\n{text}");
            assert!(
                text.contains("podcast-clip.mp3 (external)"),
                "screen:\n{text}"
            );
            assert!(text.contains("Missing audio"), "screen:\n{text}");
            assert!(
                text.contains("Enter Open · F5 Resume · F6 Rename · Del Delete · F7 File"),
                "expected Sessions key hints:\n{text}"
            );

            // Only the selected row may carry a background color (U-5).
            let mut sel_bg_rows: Vec<u16> = Vec::new();
            for y in 0..buf.area.height {
                let mut row_has_bg = false;
                for x in 0..buf.area.width {
                    let bg = buf[(x, y)].style().bg;
                    if let Some(expected_bg) = sel_bg {
                        assert!(
                            bg.is_none() || bg == Some(Color::Reset) || bg == Some(expected_bg),
                            "unexpected bg {bg:?} in theme {theme:?} at ({x},{y})"
                        );
                        if bg == Some(expected_bg) {
                            row_has_bg = true;
                        }
                    } else {
                        assert!(
                            bg.is_none() || bg == Some(Color::Reset),
                            "plain theme must not use bg color, got {bg:?}"
                        );
                    }
                }
                if row_has_bg {
                    sel_bg_rows.push(y);
                }
            }
            if sel_bg.is_some() {
                assert_eq!(
                    sel_bg_rows.len(),
                    1,
                    "exactly one selected row must have bg"
                );
            }
        }
    }

    #[test]
    fn u8_player_screen_renders_title_transcript_highlight_progress_bar_and_empty_state() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

        let mut backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        let _ = st.apply_session_updates(backend.snapshot());

        // 1. Open recorded session with 5 transcript lines & seek to line 1 (5s / 35s).
        let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
            "20261125-143000".to_string(),
        ))));
        let _ = st.apply_session_updates(backend.handle(SessionCommand::SeekToLine(1)));
        assert_eq!(st.active_tab(), ActiveTab::Player);

        let buf = render_to_buffer(&mut st, 90, 20);
        let text = buffer_to_text(&buf);
        assert!(
            text.contains("Weekly product meeting"),
            "title missing:\n{text}"
        );
        assert!(
            text.contains("녹음과 재생이 이제 단일 스레드 세션 상태를 공유합니다."),
            "current Korean line missing:\n{text}"
        );
        assert!(
            text.contains("Recording and playback now share"),
            "English line missing:\n{text}"
        );
        assert!(
            text.contains("00:05 / 00:35"),
            "progress time missing:\n{text}"
        );
        assert!(text.contains('━'), "elapsed bar missing:\n{text}");
        assert!(text.contains('─'), "remaining bar missing:\n{text}");
        assert!(
            text.contains("Space Play · ←→ Seek · Enter Jump · Esc Close"),
            "player hints missing:\n{text}"
        );

        // Current line Korean text must use primary + BOLD.
        let (x_cur, y_cur) = (0..buf.area.height)
            .find_map(|y| find_substr_x(&buf, y, "녹음과 재생이").map(|x| (x, y)))
            .expect("find current Korean line");
        assert_eq!(buf[(x_cur, y_cur)].fg, Color::Rgb(0xff, 0xff, 0xff));
        assert!(buf[(x_cur, y_cur)].modifier.contains(Modifier::BOLD));

        // Moving selection with Down highlights the selected sentence with `selected` bg.
        let _ = st.handle_key(
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            Instant::now(),
        );
        let buf_sel = render_to_buffer(&mut st, 90, 20);
        let (x_sel, y_sel) = (0..buf_sel.area.height)
            .find_map(|y| find_substr_x(&buf_sel, y, "Space로 일시정지").map(|x| (x, y)))
            .expect("find selected line");
        assert_eq!(buf_sel[(x_sel, y_sel)].bg, Color::Rgb(0x37, 0x37, 0x3d));

        // 2. Open external clip with zero transcript lines -> shows "No transcript" & live_transcribing.
        let _ = st.apply_session_updates(backend.handle(SessionCommand::ClosePlayer));
        let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
            "20261125-110000".to_string(),
        ))));
        let buf_empty = render_to_buffer(&mut st, 80, 14);
        let text_empty = buffer_to_text(&buf_empty);
        assert!(
            text_empty.contains("No transcript"),
            "screen:\n{text_empty}"
        );
        assert!(
            text_empty.contains("Transcribing live"),
            "screen:\n{text_empty}"
        );
    }

    #[test]
    fn s3b_sessions_and_player_never_panic_across_five_sizes_and_three_themes() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

        let sizes = [(120, 40), (80, 24), (60, 16), (40, 10), (39, 9)];
        for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
            let mut backend = FakeSessionBackend::new_demo();
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.set_sessions_dir_display("C:\\Users\\demo\\Documents\\RTT");
            let _ = st.apply_session_updates(backend.snapshot());
            st.set_active_tab(ActiveTab::Sessions);

            for (w, h) in sizes {
                let _ = render_to_buffer(&mut st, w, h);
            }

            let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(
                SessionId("20261125-143000".to_string()),
            )));
            for (w, h) in sizes {
                let _ = render_to_buffer(&mut st, w, h);
            }
        }
    }

    #[test]
    fn r4_1_transcribe_done_without_translation_promotes_current_and_past_source_roles() {
        for (theme, primary_fg, body_fg, muted_fg) in [
            (
                Theme::Dark,
                Color::Rgb(0xff, 0xff, 0xff),
                Color::Rgb(0xc8, 0xc8, 0xc8),
                Color::Rgb(0x8c, 0x8c, 0x8c),
            ),
            (
                Theme::Light,
                Color::Rgb(0x00, 0x00, 0x00),
                Color::Rgb(0x3c, 0x3c, 0x3c),
                Color::Rgb(0x70, 0x70, 0x70),
            ),
        ] {
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.set_display_mode(DisplayMode::Transcribe);
            st.apply_update(UiUpdate::HistoryLoaded(vec![
                mk_entry(1, "Past translated.", Some("지난 번역."), EntryState::Done),
                mk_entry(2, "Past failed.", None, EntryState::Failed),
                mk_entry(3, "Past transcribe done.", None, EntryState::Done),
                mk_entry(4, "Current transcribe done.", None, EntryState::Done),
            ]));

            let buf = render_to_buffer(&mut st, 80, 18);
            let find_row = |needle: &str| -> (u16, u16) {
                (0..buf.area.height)
                    .find_map(|y| find_substr_x(&buf, y, needle).map(|x| (x, y)))
                    .unwrap_or_else(|| panic!("missing {needle:?}:\n{}", buffer_to_text(&buf)))
            };

            // Past translated item: Korean = body, English = muted (unchanged).
            let (x, y) = find_row("지난 번역.");
            assert_eq!(buf[(x, y)].fg, body_fg);
            let (x, y) = find_row("Past translated.");
            assert_eq!(buf[(x, y)].fg, muted_fg);

            // Past failed item: stays muted.
            let (x, y) = find_row("Past failed.");
            assert_eq!(buf[(x, y)].fg, muted_fg);

            // Past Done without translation: source promoted to body (not bold).
            let (x, y) = find_row("Past transcribe done.");
            assert_eq!(buf[(x, y)].fg, body_fg);
            assert!(!buf[(x, y)].modifier.contains(Modifier::BOLD));

            // Current Done without translation: source promoted to primary + BOLD.
            let (x, y) = find_row("Current transcribe done.");
            assert_eq!(buf[(x, y)].fg, primary_fg);
            assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        }
    }

    #[test]
    fn r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present() {
        let entries = vec![
            mk_entry(1, "First line.", Some("첫째 줄."), EntryState::Done),
            mk_entry(2, "Last line.", Some("마지막 줄."), EntryState::Done),
        ];

        // 1. Framed layout (80x14): alert sits at y=11, blank spacer at y=10, last line at y=9.
        let mut framed = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        framed.apply_update(UiUpdate::HistoryLoaded(entries.clone()));
        framed.apply_update(UiUpdate::Notice("Alert text".to_string()));
        let buf_framed = render_to_buffer(&mut framed, 80, 14);
        assert!(find_substr_x(&buf_framed, 11, "Alert text").is_some());
        // Interior of row 10 (`x = 1..79`) must be completely blank (between vertical borders │).
        for x in 1..79u16 {
            assert_eq!(
                buf_framed[(x, 10)].symbol(),
                " ",
                "expected blank spacer above alert at framed y=10, x={x}:\n{}",
                buffer_to_text(&buf_framed)
            );
        }
        assert!(find_substr_x(&buf_framed, 9, "Last line.").is_some());

        // Without alert in framed layout: last line sits directly on bottom interior row y=11.
        framed.apply_update(UiUpdate::Notice(String::new()));
        let buf_no_alert = render_to_buffer(&mut framed, 80, 14);
        assert!(find_substr_x(&buf_no_alert, 11, "Last line.").is_some());

        // 2. Narrow frameless layout (38x9): footer at y=8, R3b spacer at y=7, alert at y=6,
        //    R4-3 blank spacer at y=5, last line at y=4.
        let mut narrow = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        narrow.apply_update(UiUpdate::HistoryLoaded(entries));
        narrow.apply_update(UiUpdate::Notice("Narrow alert".to_string()));
        let buf_narrow = render_to_buffer(&mut narrow, 38, 9);
        assert!(find_substr_x(&buf_narrow, 6, "Narrow alert").is_some());
        assert_row_is_completely_blank(&buf_narrow, 5);
        assert!(find_substr_x(&buf_narrow, 4, "Last line.").is_some());
    }

    #[test]
    fn r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it() {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);

        // RecordOnly framed: bottom border shows "F2 Record · F9 Mic · Tab Next tab" and NO "Enter Reply".
        st.set_display_mode(DisplayMode::RecordOnly);
        let buf_rec = render_to_buffer(&mut st, 80, 12);
        let bottom_rec = buffer_to_text(&buf_rec)
            .lines()
            .nth(10)
            .unwrap_or("")
            .to_string();
        assert!(
            bottom_rec.contains("F2 Record · F9 Mic · Tab Next tab"),
            "got: {bottom_rec}"
        );
        assert!(!bottom_rec.contains("Enter Reply"), "got: {bottom_rec}");

        // RecordOnly narrow frameless: omits "Enter Reply".
        let buf_rec_narrow = render_to_buffer(&mut st, 38, 9);
        let footer_rec = buffer_to_text(&buf_rec_narrow)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        assert!(!footer_rec.contains("Enter Reply"), "got: {footer_rec}");

        // Transcribe & Translate framed: keep "Enter Reply · F2 Record · F9 Mic · Tab Next tab".
        for mode in [DisplayMode::Transcribe, DisplayMode::Translate] {
            st.set_display_mode(mode);
            let buf = render_to_buffer(&mut st, 80, 12);
            let bottom = buffer_to_text(&buf)
                .lines()
                .nth(10)
                .unwrap_or("")
                .to_string();
            assert!(
                bottom.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"),
                "mode {mode:?} got: {bottom}"
            );
        }
    }

    #[test]
    fn mu2_mu3_status_bar_mic_states_dual_levels_and_shrink_priority() {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.03,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));

        let status_row = |s: &mut TuiState, w: u16| -> (Buffer, String) {
            let buf = render_to_buffer(s, w, 12);
            let row = buffer_to_text(&buf)
                .lines()
                .last()
                .unwrap_or("")
                .to_string();
            (buf, row)
        };

        // 1. MicMode::Off -> omitted completely on right.
        st.set_mic_state(MicMode::Off, MicCaptionsState::Off);
        let (_, r_off) = status_row(&mut st, 80);
        assert!(r_off.contains("Translate · Today $0.03"), "got: {r_off}");
        assert!(!r_off.contains("Mic"), "got: {r_off}");

        // 2. MicMode::Record -> "Mic record" (body).
        st.set_mic_state(MicMode::Record, MicCaptionsState::Off);
        let (b_rec, r_rec) = status_row(&mut st, 80);
        assert!(
            r_rec.contains("Translate · Mic record · Today $0.03"),
            "got: {r_rec}"
        );
        let x_mic = find_substr_x(&b_rec, 11, "Mic record").expect("mic record");
        assert_eq!(b_rec[(x_mic, 11)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));

        // 3. MicMode::Transcribe Pending -> "Mic transcribe…" (muted).
        st.set_mic_state(MicMode::Transcribe, MicCaptionsState::Pending);
        let (b_pend, r_pend) = status_row(&mut st, 80);
        assert!(r_pend.contains("Mic transcribe…"), "got: {r_pend}");
        let x_pend = find_substr_x(&b_pend, 11, "Mic transcribe…").expect("mic pending");
        assert_eq!(b_pend[(x_pend, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

        // 4. MicMode::Transcribe Failed -> "Mic transcribe failed" (danger).
        st.set_mic_state(
            MicMode::Transcribe,
            MicCaptionsState::Failed("failed".to_string()),
        );
        let (b_fail, r_fail) = status_row(&mut st, 80);
        assert!(r_fail.contains("Mic transcribe failed"), "got: {r_fail}");
        let x_fail = find_substr_x(&b_fail, 11, "Mic transcribe failed").expect("mic fail");
        assert_eq!(b_fail[(x_fail, 11)].fg, Color::Rgb(0xf1, 0x4c, 0x4c));

        // 5. RecordOnly + Transcribe -> "Mic transcribe" (muted).
        st.set_display_mode(DisplayMode::RecordOnly);
        st.set_mic_state(MicMode::Transcribe, MicCaptionsState::Off);
        let (b_ro, r_ro) = status_row(&mut st, 80);
        assert!(
            r_ro.contains("Record only · Mic transcribe · Today $0.03"),
            "got: {r_ro}"
        );
        let x_ro = find_substr_x(&b_ro, 11, "Mic transcribe").expect("mic ro");
        assert_eq!(b_ro[(x_ro, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

        // 6. Dual-track recording status bar & shrink priority:
        //    name -> mic level -> system level -> cost -> mic label; core & mode always stay.
        st.set_display_mode(DisplayMode::Translate);
        st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
        st.set_recording_badge(Some(RecordingBadge {
            name: "Meeting-1125".to_string(),
            elapsed_ms: 754_000,
            level_bars: [0.3, 0.7, 0.2],
            mic_level_bars: Some([0.2, 0.0, 0.0]),
        }));

        // Wide 90 (avail 88): core(10)+dual(16)+name(14)+1+right_full(40)=81 <= 88 -> everything fits.
        let (b_wide, r_wide) = status_row(&mut st, 90);
        assert!(
            r_wide.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁  Meeting-1125"),
            "got: {r_wide}"
        );
        assert!(
            r_wide.contains("Translate · Mic transcribe · Today $0.03"),
            "got: {r_wide}"
        );
        let x_lbl = find_substr_x(&b_wide, 11, "Them").expect("Them label");
        assert_eq!(b_wide[(x_lbl, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

        // Width 70 (avail 68): dual(26)+1+right_full(40)=67 <= 68 -> name dropped, dual meter + full right kept.
        let (_, r_70) = status_row(&mut st, 70);
        assert!(r_70.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁"), "got: {r_70}");
        assert!(!r_70.contains("Meeting-1125"), "got: {r_70}");
        assert!(
            r_70.contains("Translate · Mic transcribe · Today $0.03"),
            "got: {r_70}"
        );

        // Width 58 (avail 56): dual(67 > 56), single(14+1+40=55 <= 56) -> mic level dropped, system level + full right kept.
        let (_, r_58) = status_row(&mut st, 58);
        assert!(r_58.contains("● 00:12:34 ▃▆▂"), "got: {r_58}");
        assert!(!r_58.contains("Me ▂▁▁"), "got: {r_58}");
        assert!(
            r_58.contains("Translate · Mic transcribe · Today $0.03"),
            "got: {r_58}"
        );

        // Width 54 (avail 52): single(55 > 52), core(10+1+40=51 <= 52) -> both levels dropped, core + full right kept.
        let (_, r_54) = status_row(&mut st, 54);
        assert!(r_54.contains("● 00:12:34"), "got: {r_54}");
        assert!(!r_54.contains("▃▆▂"), "got: {r_54}");
        assert!(
            r_54.contains("Translate · Mic transcribe · Today $0.03"),
            "got: {r_54}"
        );

        // Width 44 (avail 42): core+full(51 > 42), core+mode_mic(10+1+26=37 <= 42) -> cost dropped, mic label kept!
        let (_, r_44) = status_row(&mut st, 44);
        assert!(r_44.contains("● 00:12:34"), "got: {r_44}");
        assert!(r_44.contains("Translate · Mic transcribe"), "got: {r_44}");
        assert!(!r_44.contains("$0.03"), "got: {r_44}");
    }

    #[test]
    fn mu4_mu8_dialogue_layout_widths_40_80_120_right_edge_highlight_and_mic_off_equivalence() {
        let mk_sp =
            |id: u64, src: &str, ko: Option<&str>, state: EntryState, speaker: Option<Speaker>| {
                LogEntry {
                    id: SentenceId(id),
                    at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
                    source: src.to_string(),
                    translation: ko.map(str::to_string),
                    state,
                    speaker,
                    lang: None,
                }
            };

        // 1. Mic off / all speaker=None must render identically to classic non-dialogue path.
        let mut st_classic = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st_classic.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_sp(1, "Past line.", Some("지난 문장."), EntryState::Done, None),
            mk_sp(
                2,
                "Current line.",
                Some("현재 문장."),
                EntryState::Done,
                None,
            ),
        ]));
        let buf_classic = render_to_buffer(&mut st_classic, 80, 14);
        assert_no_dim_and_no_bg(&buf_classic);
        // Content starts at x=2 (left edge) with no right-aligned shift.
        let (x_cur, _) = (0..buf_classic.area.height)
            .find_map(|y| find_substr_x(&buf_classic, y, "현재 문장.").map(|x| (x, y)))
            .expect("classic current");
        assert_eq!(x_cur, 2);

        // 2. Dialogue layout with Them, Me (with & without translation), Unknown, and Me as newest.
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_sp(
                1,
                "Hey, welcome back.",
                Some("안녕, 다시 온 걸 환영해."),
                EntryState::Done,
                Some(Speaker::Them),
            ),
            mk_sp(
                2,
                "I finished the game, 한글 mixed.",
                Some("게임 다 깼어."),
                EntryState::Done,
                Some(Speaker::Me),
            ),
            mk_sp(
                3,
                "Too easy? I died ten times.",
                Some("너무 쉽다고? 열 번 죽었는데."),
                EntryState::Done,
                Some(Speaker::Unknown),
            ),
            mk_sp(
                4,
                "Maybe you just need a better build.",
                None,
                EntryState::Done,
                Some(Speaker::Me),
            ),
        ]));

        for w in [40u16, 80, 120] {
            let buf = render_to_buffer(&mut st, w, 24);
            assert_no_dim_and_no_bg(&buf);
            assert_no_background_colors(&buf);

            // Content interior is x = 2 .. right_edge_x (left of side-by-side divider at w=120, L-2).
            let inner_w = w - 2;
            let right_edge_x = if inner_w >= 100 {
                let notes_box_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
                1 + inner_w - notes_box_w - 2
            } else {
                w - 2
            };

            // Find highlighted last non-Me entry (id=3, Unknown) and trailing newest Me entry (id=4).
            let (x_unk, y_unk) = (1..22u16)
                .find_map(|y| find_substr_x(&buf, y, "너무 쉽다고?").map(|x| (x, y)))
                .unwrap_or_else(|| {
                    panic!("missing Unknown entry at w={w}:\n{}", buffer_to_text(&buf))
                });
            let (x_me4, y_me4) = (1..22u16)
                .find_map(|y| find_substr_x(&buf, y, "Maybe you").map(|x| (x, y)))
                .unwrap_or_else(|| {
                    panic!(
                        "missing newest Me entry at w={w}:\n{}",
                        buffer_to_text(&buf)
                    )
                });

            // Chronological order: Unknown(3) MUST appear above Me(4).
            assert!(y_unk < y_me4, "expected chronological order at w={w}");

            // Highlight: Unknown(3) Korean is primary + BOLD; left-aligned at x=2.
            assert_eq!(x_unk, 2);
            assert_eq!(buf[(x_unk, y_unk)].fg, Color::Rgb(0xff, 0xff, 0xff));
            assert!(buf[(x_unk, y_unk)].modifier.contains(Modifier::BOLD));

            // Newest Me(4): body (NOT primary, NOT bold), and touches exact right edge!
            assert_eq!(buf[(x_me4, y_me4)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));
            assert!(!buf[(x_me4, y_me4)].modifier.contains(Modifier::BOLD));
            // Check the last non-space cell on y_me4 reaches right_edge_x - 1 (exact right flush).
            let mut last_used_end = 0u16;
            let mut cx = 2u16;
            while cx < right_edge_x {
                let sym = buf[(cx, y_me4)].symbol();
                let cw = display_width(sym).max(1) as u16;
                if sym != " " {
                    last_used_end = cx + cw;
                }
                cx += cw;
            }
            assert_eq!(
                last_used_end,
                right_edge_x,
                "Me line must touch exact right content edge at w={w}:\n{}",
                buffer_to_text(&buf)
            );

            // Me(2) with translate_me Korean: English on top (body) and Korean below (muted),
            // both flush right to `right_edge_x`.
            if let Some((x_me2_ko, y_me2_ko)) =
                (1..22u16).find_map(|y| find_substr_x(&buf, y, "게임 다 깼어.").map(|x| (x, y)))
            {
                assert_eq!(buf[(x_me2_ko, y_me2_ko)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
                assert!(!buf[(x_me2_ko, y_me2_ko)].modifier.contains(Modifier::BOLD));
                let ko_w = display_width("게임 다 깼어.") as u16;
                assert_eq!(x_me2_ko + ko_w, right_edge_x);
            }
        }

        // 3. Narrow frameless layout (38x12): keeps right alignment at 100% width with zero bg.
        let buf_narrow = render_to_buffer(&mut st, 38, 12);
        assert_no_background_colors(&buf_narrow);
        let (_, y_me_n) = (0..10u16)
            .find_map(|y| find_substr_x(&buf_narrow, y, "Maybe you").map(|x| (x, y)))
            .expect("Me in narrow layout");
        let mut last_end_n = 0u16;
        let mut cx = 1u16;
        while cx < 37 {
            let sym = buf_narrow[(cx, y_me_n)].symbol();
            let cw = display_width(sym).max(1) as u16;
            if sym != " " {
                last_end_n = cx + cw;
            }
            cx += cw;
        }
        assert_eq!(last_end_n, 37, "narrow Me line must touch right edge");
    }

    #[test]
    fn mu5_player_dialogue_layout_and_full_width_selected_background() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

        let mut backend = FakeSessionBackend::new_dialogue_demo(MicMode::Transcribe);
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        let _ = st.apply_session_updates(backend.snapshot());
        let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
            "20261126-dialogue".to_string(),
        ))));
        // Seek to line 4 (Me, newest line) -> playback highlights last non-Me line 3 (Them), NOT Me!
        let _ = st.apply_session_updates(backend.handle(SessionCommand::SeekToLine(4)));

        let buf = render_to_buffer(&mut st, 80, 22);
        let (x_them, y_them) = (1..20u16)
            .find_map(|y| find_substr_x(&buf, y, "너무 쉽다고?").map(|x| (x, y)))
            .expect("Them line in player");
        assert_eq!(x_them, 2);
        assert_eq!(buf[(x_them, y_them)].fg, Color::Rgb(0xff, 0xff, 0xff));
        assert!(buf[(x_them, y_them)].modifier.contains(Modifier::BOLD));

        let (x_me, y_me) = (1..20u16)
            .find_map(|y| find_substr_x(&buf, y, "Maybe you just need").map(|x| (x, y)))
            .expect("Me line in player");
        assert!(x_me > 2, "Me line must be right-aligned in player");
        assert_eq!(buf[(x_me, y_me)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));
        assert!(!buf[(x_me, y_me)].modifier.contains(Modifier::BOLD));

        // Manually select Me line (index 4 -> Up then Down disables follow and selects line 4).
        let t0 = Instant::now();
        let _ = st.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), t0);
        let _ = st.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), t0);
        let buf_sel = render_to_buffer(&mut st, 80, 22);
        let (_, y_sel_me) = (1..20u16)
            .find_map(|y| find_substr_x(&buf_sel, y, "Maybe you just need").map(|x| (x, y)))
            .expect("selected Me line");

        // MU-5: selected background must cover the FULL content width (x = 2..78) of the Me row!
        for x in 2..78u16 {
            assert_eq!(
                buf_sel[(x, y_sel_me)].bg,
                Color::Rgb(0x37, 0x37, 0x3d),
                "expected full-width selected bg at ({x}, {y_sel_me})"
            );
        }
    }

    #[test]
    fn t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow() {
        let row_at = |buf: &Buffer, row: usize| -> String {
            buffer_to_text(buf)
                .lines()
                .nth(row)
                .unwrap_or_default()
                .to_string()
        };

        // 1. All three modes include "F10 Lang · Ctrl+L Clear" at width 80 while keeping existing hints intact.
        for (mode, expected_existing) in [
            (
                DisplayMode::Translate,
                "Enter Reply · F2 Record · F9 Mic · Tab Next tab",
            ),
            (
                DisplayMode::Transcribe,
                "Enter Reply · F2 Record · F9 Mic · Tab Next tab",
            ),
            (DisplayMode::RecordOnly, "F2 Record · F9 Mic · Tab Next tab"),
        ] {
            let mut st = TuiState::new(UtcOffset::UTC);
            st.set_display_mode(mode);
            let buf = render_to_buffer(&mut st, 80, 14);
            let bottom_border = row_at(&buf, 12);
            let expected_full = format!("{expected_existing} · F10 Lang · Ctrl+L Clear");
            assert!(
                bottom_border.contains(&expected_full),
                "mode {mode:?} at w=80 must show '{expected_full}', got: {bottom_border}"
            );
        }

        // 2. Narrow framed width drops "Ctrl+L Clear" FIRST while keeping F10 Lang and existing hints intact.
        let mut st_tr = TuiState::new(UtcOffset::UTC);
        st_tr.set_display_mode(DisplayMode::Translate);
        let buf_narrow_tr = render_to_buffer(&mut st_tr, 64, 14);
        let border_narrow_tr = row_at(&buf_narrow_tr, 12);
        assert!(
            !border_narrow_tr.contains("Ctrl+L"),
            "Translate at w=64 must drop Ctrl+L first: {border_narrow_tr}"
        );
        assert!(
            border_narrow_tr.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang"),
            "Translate at w=64 must keep F10 Lang when Ctrl+L drops: {border_narrow_tr}"
        );

        let mut st_rec = TuiState::new(UtcOffset::UTC);
        st_rec.set_display_mode(DisplayMode::RecordOnly);
        let buf_narrow_rec = render_to_buffer(&mut st_rec, 52, 14);
        let border_narrow_rec = row_at(&buf_narrow_rec, 12);
        assert!(
            !border_narrow_rec.contains("Ctrl+L"),
            "RecordOnly at w=52 must drop Ctrl+L first: {border_narrow_rec}"
        );
        assert!(
            border_narrow_rec.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang"),
            "RecordOnly at w=52 must keep F10 Lang when Ctrl+L drops: {border_narrow_rec}"
        );

        // 3. Clearing produces the normal empty state with no new toast/notice text.
        let mut st_cleared = TuiState::new(UtcOffset::UTC);
        st_cleared.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Hello.",
            Some("안녕."),
            EntryState::Done,
        )));
        let _ = st_cleared.clear_live();
        assert_eq!(st_cleared.active_alert(), None);
        let cleared_screen = buffer_to_text(&render_to_buffer(&mut st_cleared, 80, 14));
        assert!(!cleared_screen.contains("Hello."));
        assert!(!cleared_screen.contains("Cleared"));
    }

    #[test]
    fn lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow() {
        use rtt_core::Lang;
        use rtt_session_core::SessionUpdate;

        let status_row = |st: &mut TuiState, w: u16| -> (Buffer, String) {
            let buf = render_to_buffer(st, w, 12);
            let row = buffer_to_text(&buf)
                .lines()
                .last()
                .unwrap_or("")
                .to_string();
            (buf, row)
        };
        let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
        let body_fg = Color::Rgb(0xc8, 0xc8, 0xc8);
        let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);
        let danger_fg = Color::Rgb(0xf1, 0x4c, 0x4c);

        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.03,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));

        // 1. Translate: "Translate English→Korean" (body)
        st.set_display_mode(DisplayMode::Translate);
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: installed.clone(),
            target: Lang::Ko,
        }));
        let (b_tr, r_tr) = status_row(&mut st, 80);
        assert!(
            r_tr.contains("Translate English→Korean · Today $0.03"),
            "got: {r_tr}"
        );
        let x_tr = find_substr_x(&b_tr, 11, "Translate English→Korean").expect("translate lang");
        assert_eq!(b_tr[(x_tr, 11)].fg, body_fg);

        // 2. Transcribe: "Transcribe English" (body)
        st.set_display_mode(DisplayMode::Transcribe);
        let (_, r_ts) = status_row(&mut st, 80);
        assert!(
            r_ts.contains("Transcribe English · Today $0.03"),
            "got: {r_ts}"
        );
        assert!(!r_ts.contains('→'), "got: {r_ts}");

        // 3. RecordOnly: "Record only" (no language part)
        st.set_display_mode(DisplayMode::RecordOnly);
        let (_, r_ro) = status_row(&mut st, 80);
        assert!(r_ro.contains("Record only · Today $0.03"), "got: {r_ro}");
        assert!(!r_ro.contains("English"), "got: {r_ro}");

        // 4. Same language in Translate: "Translate Korean→Korean" (muted) + one-shot notice
        st.set_display_mode(DisplayMode::Translate);
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
            installed: installed.clone(),
            target: Lang::Ko,
        }));
        let (b_same, r_same) = status_row(&mut st, 80);
        assert!(
            r_same.contains("Translate Korean→Korean · Today $0.03"),
            "got: {r_same}"
        );
        let x_same = find_substr_x(&b_same, 11, "Translate Korean→Korean").expect("same lang");
        assert_eq!(b_same[(x_same, 11)].fg, muted_fg);
        assert!(buffer_to_text(&b_same).contains(
            "Caption language and target language are the same, so nothing is translated"
        ));

        // 5. Applying: "<to>…" (muted)
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Applying {
                to: CaptionLocale::KoKr,
            },
            installed: installed.clone(),
            target: Lang::En,
        }));
        let (b_app, r_app) = status_row(&mut st, 80);
        assert!(
            r_app.contains("Translate Korean…→English · Today $0.03"),
            "got: {r_app}"
        );
        let x_app = find_substr_x(&b_app, 11, "Korean…").expect("applying");
        assert_eq!(b_app[(x_app, 11)].fg, muted_fg);

        // 6. NeedsRestart: "<to>" (muted) + notice alert
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::NeedsRestart {
                to: CaptionLocale::KoKr,
            },
            installed: installed.clone(),
            target: Lang::En,
        }));
        let (b_nr, r_nr) = status_row(&mut st, 80);
        assert!(
            r_nr.contains("Translate Korean→English · Today $0.03"),
            "got: {r_nr}"
        );
        let x_nr = find_substr_x(&b_nr, 11, "Korean").expect("needs restart");
        assert_eq!(b_nr[(x_nr, 11)].fg, muted_fg);
        assert!(buffer_to_text(&b_nr).contains("Restart Live Captions to switch to Korean"));

        // 7. Failed: "<to>" (muted) + RED danger alert
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Failed {
                to: CaptionLocale::KoKr,
                reason: "timeout".to_string(),
            },
            installed: installed.clone(),
            target: Lang::En,
        }));
        let (b_fl, r_fl) = status_row(&mut st, 80);
        assert!(
            r_fl.contains("Translate Korean→English · Today $0.03"),
            "got: {r_fl}"
        );
        let x_fl = find_substr_x(&b_fl, 11, "Korean").expect("failed status");
        assert_eq!(b_fl[(x_fl, 11)].fg, muted_fg);
        let (x_err, y_err) = (0..b_fl.area.height)
            .find_map(|y| {
                find_substr_x(&b_fl, y, "Could not switch to Korean: timeout").map(|x| (x, y))
            })
            .expect("failed red alert");
        assert_eq!(b_fl[(x_err, y_err)].fg, danger_fg);

        // 8. Unknown: language part omitted
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Unknown,
            installed: installed.clone(),
            target: Lang::Ko,
        }));
        let (_, r_unk) = status_row(&mut st, 80);
        assert!(r_unk.contains("Translate · Today $0.03"), "got: {r_unk}");
        assert!(!r_unk.contains('→'), "got: {r_unk}");

        // 9. Narrow width drops language part FIRST while keeping mode, mic, cost, and recording.
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed,
            target: Lang::Ko,
        }));
        st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
        // Idle at width 44 (avail 42): "Translate English→Korean · Mic transcribe · Today $0.03" = 55 > 42,
        // dropping language gives "Translate · Mic transcribe · Today $0.03" = 40 <= 42 -> mic and cost stay!
        let (_, r_narrow_idle) = status_row(&mut st, 44);
        assert!(
            r_narrow_idle.contains("Translate · Mic transcribe · Today $0.03"),
            "narrow idle must drop language first while keeping mode/mic/cost, got: {r_narrow_idle}"
        );
        assert!(
            !r_narrow_idle.contains("English→Korean"),
            "got: {r_narrow_idle}"
        );

        // Recording at width 56 (avail 54) with session name: language drops before name/level/cost.
        st.set_mic_state(MicMode::Off, MicCaptionsState::Off);
        st.set_recording_badge(Some(RecordingBadge {
            name: "Meeting-1125".to_string(),
            elapsed_ms: 754_000,
            level_bars: [0.3, 0.7, 0.2],
            mic_level_bars: None,
        }));
        let (_, r_narrow_rec) = status_row(&mut st, 56);
        assert!(
            r_narrow_rec.contains("● 00:12:34 ▃▆▂  Meeting-1125"),
            "got: {r_narrow_rec}"
        );
        assert!(
            r_narrow_rec.contains("Translate · Today $0.03"),
            "got: {r_narrow_rec}"
        );
        assert!(
            !r_narrow_rec.contains("English→Korean"),
            "got: {r_narrow_rec}"
        );
    }

    #[test]
    fn lang_t5_live_hints_include_f10_lang_and_drop_ctrl_l_then_f10_when_narrow() {
        let bottom_row = |st: &mut TuiState, w: u16| -> String {
            let buf = render_to_buffer(st, w, 12);
            buffer_to_text(&buf)
                .lines()
                .nth(10)
                .unwrap_or("")
                .to_string()
        };

        // Translate / Transcribe: w=80 has both, w=64 drops Ctrl+L keeping F10, w=52 drops F10 keeping Tab Next tab.
        for mode in [DisplayMode::Translate, DisplayMode::Transcribe] {
            let mut st = TuiState::new(UtcOffset::UTC);
            st.set_display_mode(mode);

            let w80 = bottom_row(&mut st, 80);
            assert!(
                w80.contains("Tab Next tab · F10 Lang · Ctrl+L Clear"),
                "mode {mode:?} w=80: {w80}"
            );

            let w64 = bottom_row(&mut st, 64);
            assert!(!w64.contains("Ctrl+L"), "mode {mode:?} w=64: {w64}");
            assert!(
                w64.contains("Tab Next tab · F10 Lang"),
                "mode {mode:?} w=64: {w64}"
            );

            let w52 = bottom_row(&mut st, 52);
            assert!(!w52.contains("Ctrl+L"), "mode {mode:?} w=52: {w52}");
            assert!(!w52.contains("F10"), "mode {mode:?} w=52: {w52}");
            assert!(
                w52.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"),
                "mode {mode:?} w=52: {w52}"
            );
        }

        // RecordOnly: w=80 has both, w=52 drops Ctrl+L keeping F10, w=40 drops F10 keeping Tab Next tab.
        let mut st_ro = TuiState::new(UtcOffset::UTC);
        st_ro.set_display_mode(DisplayMode::RecordOnly);
        let ro80 = bottom_row(&mut st_ro, 80);
        assert!(ro80.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear"));
        let ro52 = bottom_row(&mut st_ro, 52);
        assert!(!ro52.contains("Ctrl+L"));
        assert!(ro52.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang"));
        let ro40 = bottom_row(&mut st_ro, 40);
        assert!(!ro40.contains("Ctrl+L"));
        assert!(!ro40.contains("F10"));
        assert!(ro40.contains("F2 Record · F9 Mic · Tab Next tab"));
    }

    #[test]
    fn lang_t6_reply_renders_with_and_without_gloss_and_copies_text() {
        use crate::state::TuiAction;

        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        let t0 = Instant::now();

        // 1. Glossed replies: both text and gloss lines render; key 2 copies text.
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
        let buf_glossed = render_to_buffer(&mut st, 80, 18);
        let text_glossed = buffer_to_text(&buf_glossed);
        assert!(text_glossed.contains("1 Doing great, thanks!"));
        assert!(text_glossed.contains("잘 지내, 고마워!"));
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE), t0),
            (
                true,
                TuiAction::CopyToClipboard("Pretty busy this week.".to_string())
            )
        );

        // 2. Unglossed replies (gloss: None, same-language): only reply sentences render, no blank gloss line; copy still copies text.
        let unglossed = ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_text: "오늘 일정 어때?".to_string(),
                target_gloss: None,
                replies: vec![
                    ReplyPair {
                        text: "오후에 잠깐 시간 돼.".to_string(),
                        gloss: None,
                    },
                    ReplyPair {
                        text: "오늘은 좀 바빠서 내일이 나아.".to_string(),
                        gloss: None,
                    },
                    ReplyPair {
                        text: "점심 이후에 이야기하자.".to_string(),
                        gloss: None,
                    },
                ],
            }),
            usage: Usage::default(),
        };
        st.apply_update(UiUpdate::Reply(ReplyState::Done(unglossed)));
        let buf_plain = render_to_buffer(&mut st, 80, 18);
        let text_plain = buffer_to_text(&buf_plain);
        assert!(text_plain.contains("1 오후에 잠깐 시간 돼."));
        assert!(text_plain.contains("2 오늘은 좀 바빠서 내일이 나아."));
        assert!(text_plain.contains("3 점심 이후에 이야기하자."));
        // Verify lines 1, 2, 3 sit on consecutive rows (no extra blank gloss rows between them).
        let y1 = (0..buf_plain.area.height)
            .find(|&y| find_substr_x(&buf_plain, y, "1 오후에").is_some())
            .expect("reply 1");
        let y2 = (0..buf_plain.area.height)
            .find(|&y| find_substr_x(&buf_plain, y, "2 오늘은").is_some())
            .expect("reply 2");
        let y3 = (0..buf_plain.area.height)
            .find(|&y| find_substr_x(&buf_plain, y, "3 점심").is_some())
            .expect("reply 3");
        assert_eq!(
            y2,
            y1 + 1,
            "gloss=None must not insert extra row:\n{text_plain}"
        );
        assert_eq!(
            y3,
            y2 + 1,
            "gloss=None must not insert extra row:\n{text_plain}"
        );

        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), t0),
            (
                true,
                TuiAction::CopyToClipboard("오후에 잠깐 시간 돼.".to_string())
            )
        );
    }

    #[test]
    fn lang_t8_f10_panel_styling_and_single_installed_pack_hint() {
        use rtt_core::Lang;
        use rtt_session_core::SessionUpdate;

        let t0 = Instant::now();
        let primary_fg = Color::Rgb(0xff, 0xff, 0xff);
        let body_fg = Color::Rgb(0xc8, 0xc8, 0xc8);
        let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);

        // 1. Multiple installed locales: single-pack hint is NOT shown; styling matches U-L1.
        let mut st_multi = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        let _ = st_multi.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        }));
        let _ = st_multi.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE), t0);

        let buf_multi = render_to_buffer(&mut st_multi, 80, 16);
        assert_no_dim_and_no_bg(&buf_multi);
        let text_multi = buffer_to_text(&buf_multi);
        assert!(
            text_multi.contains("Caption language   English (US)"),
            "got:\n{text_multi}"
        );
        assert!(
            text_multi.contains("Translate to       Korean"),
            "got:\n{text_multi}"
        );
        assert!(
            text_multi.contains("↑↓ Move · ←→ Change · Enter Apply · Esc Close"),
            "got:\n{text_multi}"
        );
        assert!(
            !text_multi.contains("speech language pack in Windows Settings"),
            "multi-pack must not show single-pack hint:\n{text_multi}"
        );

        // Selected row value = primary + BOLD; other row value = body; labels = muted; keys = body; desc = muted.
        let (x_lbl1, y_row1) = (0..buf_multi.area.height)
            .find_map(|y| find_substr_x(&buf_multi, y, "Caption language").map(|x| (x, y)))
            .expect("caption label");
        let x_val1 = find_substr_x(&buf_multi, y_row1, "English (US)").expect("caption value");
        assert_eq!(buf_multi[(x_lbl1, y_row1)].fg, muted_fg);
        assert_eq!(buf_multi[(x_val1, y_row1)].fg, primary_fg);
        assert!(buf_multi[(x_val1, y_row1)]
            .modifier
            .contains(Modifier::BOLD));

        let (x_lbl2, y_row2) = (0..buf_multi.area.height)
            .find_map(|y| find_substr_x(&buf_multi, y, "Translate to").map(|x| (x, y)))
            .expect("target label");
        let x_val2 = find_substr_x(&buf_multi, y_row2, "Korean").expect("target value");
        assert_eq!(buf_multi[(x_lbl2, y_row2)].fg, muted_fg);
        assert_eq!(buf_multi[(x_val2, y_row2)].fg, body_fg);
        assert!(!buf_multi[(x_val2, y_row2)]
            .modifier
            .contains(Modifier::BOLD));

        // Key hints inside panel: key names brighter (body) than descriptions (muted),
        // and not duplicated on the bottom frame border.
        let (x_key, y_hint_row) = (0..buf_multi.area.height)
            .find_map(|y| find_substr_x(&buf_multi, y, "↑↓ Move").map(|x| (x, y)))
            .expect("panel key hints row");
        let x_desc = find_substr_x(&buf_multi, y_hint_row, "Move").expect("panel key desc");
        assert_eq!(buf_multi[(x_key, y_hint_row)].fg, body_fg);
        assert_eq!(buf_multi[(x_desc, y_hint_row)].fg, muted_fg);
        let bottom_border = buffer_to_text(&buf_multi)
            .lines()
            .nth(usize::from(buf_multi.area.height - 2))
            .unwrap_or("")
            .to_string();
        assert!(
            !bottom_border.contains("Move"),
            "panel hints must not duplicate on bottom border: {bottom_border}"
        );

        // 2. Single installed locale (T-8): shows muted Windows speech-pack hint line.
        let mut st_one = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        let _ = st_one.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs],
            target: Lang::Ko,
        }));
        let _ = st_one.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE), t0);

        let buf_one = render_to_buffer(&mut st_one, 80, 16);
        assert_no_dim_and_no_bg(&buf_one);
        let text_one = buffer_to_text(&buf_one);
        assert!(
            text_one
                .contains("Other languages appear after you install their speech language pack"),
            "T-8 single-pack hint missing:\n{text_one}"
        );
        assert!(
            text_one.contains("Windows Settings"),
            "T-8 single-pack hint Windows Settings missing:\n{text_one}"
        );
        let (x_hint, y_hint) = (0..buf_one.area.height)
            .find_map(|y| find_substr_x(&buf_one, y, "Other languages appear").map(|x| (x, y)))
            .expect("single-pack hint row");
        assert_eq!(buf_one[(x_hint, y_hint)].fg, muted_fg);

        // Also renders cleanly at 40 cols without background or panic.
        let buf_40 = render_to_buffer(&mut st_one, 40, 14);
        assert_no_dim_and_no_bg(&buf_40);
        let text_40 = buffer_to_text(&buf_40);
        assert!(
            text_40.contains("Caption language   English (US)"),
            "40 cols:\n{text_40}"
        );
        assert!(
            text_40.contains("Translate to       Korean"),
            "40 cols:\n{text_40}"
        );
    }
}
