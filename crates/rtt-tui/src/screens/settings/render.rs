//! Settings popup frame, overview rendering, dropdown overlay dispatch, and shared render helpers
//! (`onboard-plan` U-4, `notes-plan` N-U5/N-U6, `review-plan` R-19, `setpop-plan` 3.2 & 3.3).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::Provider;
use rtt_runtime::APP_VERSION;
use rtt_session_core::{CaptionLocaleState, KeyOrigin, LanguageStatus, MicMode, SettingsStatus};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::chrome::ctx::RenderCtx;
use crate::chrome::hints::{
    border_hint_segments_to_spans, border_hint_segments_width, expand_hint_items,
    register_hint_segment_hits, select_hint_candidate_with,
};
use crate::chrome::{MIN_FRAMED_HEIGHT, MIN_FRAMED_WIDTH, SCROLLBAR_THUMB_SYMBOL};
use crate::hit::{HitMap, HitTarget, ScrollTarget};
use crate::key_config::DEFAULT_KEYMAP;
use crate::keymap::{self, HintItem, KeyContext};
use crate::screens::settings::dropdown::{
    clear_box_area, draw_rounded_box, render_dropdown, render_loading_dropdown, DropdownHeader,
    DropdownView,
};
use crate::screens::settings::key_input::render_key_input_rows;
use crate::screens::settings::keys::SONIOX_KEY_INPUT_HINTS;
use crate::screens::settings::model_picker::{format_probe_seconds, render_model_picker_with_ctx};
use crate::screens::settings::{
    format_review_setting_value, ScrollbarMetrics, SettingsRow, SettingsSubView, SettingsTabState,
    KEY_REMOVE_CONFIRM_TEXT, SAME_AS_TRANSLATION_LABEL,
};
use crate::state::{SpeakerVoices, TuiState};
use crate::theme::Theme;
use crate::wrap::{
    display_width, middle_truncate_path, render_span_line_clipped, truncate_to_width, wrap_text,
};

/// Number of inner lines in the full Settings overview (section headings, rows, spacers and version).
const OVERVIEW_CONTENT_LINES: u16 = 23;

/// Maximum width of the centered Settings popup (`setpop-plan` 3.2).
const POPUP_MAX_WIDTH: u16 = 78;

/// Column offset from `text_area.x` where row values begin (22-column alignment).
const VALUE_COLUMN_OFFSET: u16 = 22;

// ---- Shared rendering helpers (U-2, U-3, U-4) ----

pub(crate) type StyledSpanLine = Vec<(String, Style)>;
pub(crate) type HitSpanLine = Vec<(String, Style, Option<HitTarget>)>;

/// Read-only view data bundled for [`render_settings_tab_with_ctx`] (`screens-plan` 4.3 R-1).
pub(crate) struct SettingsTabView<'a> {
    pub(crate) status: &'a SettingsStatus,
    pub(crate) languages: &'a LanguageStatus,
    pub(crate) translate_me: bool,
    pub(crate) mic_mode: MicMode,
    pub(crate) speaker_voices: SpeakerVoices,
    pub(crate) app_version: &'a str,
    pub(crate) exe_path_display: &'a str,
}

enum OverviewLine {
    Plain(StyledSpanLine),
    SettingsRow(SettingsRow, StyledSpanLine),
}

struct OverviewLines {
    lines: Vec<OverviewLine>,
    selected_line_idx: usize,
    selected_section_idx: usize,
}

/// Computes the Settings popup rectangle for terminal `area` (`setpop-plan` 3.2):
/// - Full screen when `width < 40` or `height < 10`.
/// - Centered otherwise, with `width = min(78, W - 4)` and `height = min(content + 2, H - 4)`.
#[must_use]
pub fn compute_settings_popup_rect(area: Rect) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    if area.width < MIN_FRAMED_WIDTH || area.height < MIN_FRAMED_HEIGHT {
        return area;
    }
    let width = POPUP_MAX_WIDTH.min(area.width.saturating_sub(4));
    let height = OVERVIEW_CONTENT_LINES
        .saturating_add(2)
        .min(area.height.saturating_sub(4));
    let x = area.x.saturating_add(area.width.saturating_sub(width) / 2);
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

pub(crate) fn render_span_line_clipped_with_hits(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style, Option<HitTarget>)],
    hit_map: &mut HitMap,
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
            let w_u16 = w as u16;
            match (active_hit, *target) {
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

/// Renders the in-pane key hint row for a Settings sub-view from `items` bound in `ctx`.
pub(crate) fn render_settings_subview_hints(
    x: u16,
    y: u16,
    max_width: usize,
    (ctx, items): (KeyContext, &'static [HintItem]),
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let spans: HitSpanLine = expand_hint_items(ctx, items)
        .into_iter()
        .map(|(text, is_key, target)| {
            let style = if is_key { theme.body() } else { theme.muted() };
            (text.to_string(), style, target)
        })
        .collect();
    render_span_line_clipped_with_hits(x, y, max_width, &spans, hit_map, buf);
}

pub(crate) fn render_spinner_line(
    x: u16,
    y: u16,
    max_width: usize,
    label: &str,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    buf: &mut Buffer,
) {
    if max_width == 0 {
        return;
    }
    let muted = theme.muted();
    let throbber = Throbber::default()
        .style(muted)
        .throbber_style(muted)
        .throbber_set(BRAILLE_SIX)
        .use_type(WhichUse::Spin);
    let spin_w = max_width.min(2) as u16;
    StatefulWidget::render(throbber, Rect::new(x, y, spin_w, 1), buf, throbber_state);
    if max_width > 2 {
        let clipped = truncate_to_width(label, max_width - 2);
        buf.set_stringn(x.saturating_add(2), y, &clipped, max_width - 2, muted);
    }
}

/// Renders the centered (or full-screen on tiny terminals) Settings popup on top of the active
/// background screen (`setpop-plan` 3.1..3.3).
pub(crate) fn render_settings_popup(area: Rect, state: &mut TuiState, buf: &mut Buffer) {
    let popup = compute_settings_popup_rect(area);
    if popup.width == 0 || popup.height == 0 {
        return;
    }

    let theme = state.theme();
    let status = state.settings_status().clone();
    let languages = state.language_status().clone();
    let translate_me = state.translate_me();
    let mic_mode = state.mic_mode();
    let speaker_voices = state.speaker_voices();
    let exe_path = state.exe_path_display().to_string();
    let mut settings_tab = state.settings_tab().clone();
    settings_tab.overview_scrollbar = ScrollbarMetrics::default();
    settings_tab.list_scrollbar = ScrollbarMetrics::default();
    let active_ctx = state.active_key_context();
    let dropdown_open = settings_tab.is_dropdown_open();

    let (throbber_state, hit_map) = state.throbber_and_hit_map_mut();
    let mut ctx = RenderCtx {
        theme,
        hit_map,
        throbber: throbber_state,
    };

    // Drop occluded hit regions from the underlying screen so background clicks close the popup.
    ctx.hit_map.clear();
    ctx.hit_map.push(area, HitTarget::SettingsBackdrop);
    clear_box_area(popup, area.x, buf);

    let has_frame = popup.width >= 6 && popup.height >= 3;
    if has_frame {
        draw_rounded_box(popup, theme, buf);
        render_popup_title(popup, theme, buf);
    }
    ctx.hit_map.push(popup, HitTarget::SettingsPopup);

    let (text_area, sb_area, dropdown_bounds) = if has_frame {
        let inner_h = popup.height.saturating_sub(2);
        let text_area = Rect::new(
            popup.x.saturating_add(2),
            popup.y.saturating_add(1),
            popup.width.saturating_sub(4),
            inner_h,
        );
        let sb_area = Rect::new(
            popup.right().saturating_sub(2),
            popup.y.saturating_add(1),
            1,
            inner_h,
        );
        let dd_bounds = if inner_h >= 6 {
            Rect::new(
                popup.x.saturating_add(1),
                popup.y.saturating_add(1),
                popup.width.saturating_sub(2),
                inner_h,
            )
        } else {
            area
        };
        (text_area, sb_area, dd_bounds)
    } else {
        (
            popup,
            Rect::new(popup.right().saturating_sub(1), popup.y, 1, popup.height),
            area,
        )
    };

    let view = SettingsTabView {
        status: &status,
        languages: &languages,
        translate_me,
        mic_mode,
        speaker_voices,
        app_version: APP_VERSION,
        exe_path_display: &exe_path,
    };

    if render_full_popup_subview(text_area, sb_area, &mut settings_tab, &mut ctx, buf) {
        *state.settings_tab_mut() = settings_tab;
        return;
    }

    let anchor_row_y =
        render_overview_body(text_area, sb_area, &mut settings_tab, &view, &mut ctx, buf);

    if dropdown_open {
        // Clicking anywhere outside the dropdown closes only the dropdown (keeping popup open).
        ctx.hit_map.push(area, HitTarget::SettingsDropdownBackdrop);
        if has_frame && !is_loading_subview(&settings_tab.sub_view) {
            render_popup_bottom_hints(popup, active_ctx, &mut ctx, buf);
        }
        let preferred_x = text_area.x.saturating_add(VALUE_COLUMN_OFFSET);
        render_active_dropdown(
            dropdown_bounds,
            anchor_row_y,
            preferred_x,
            &mut settings_tab,
            &mut ctx,
            buf,
        );
    } else if has_frame {
        render_popup_bottom_hints(popup, KeyContext::SettingsOverview, &mut ctx, buf);
    }

    *state.settings_tab_mut() = settings_tab;
}

fn is_loading_subview(sub_view: &SettingsSubView) -> bool {
    matches!(
        sub_view,
        SettingsSubView::LoadingModels { .. }
            | SettingsSubView::LoadingDestinations
            | SettingsSubView::LoadingReviewDatabases { .. }
    )
}

fn render_popup_title(popup: Rect, theme: Theme, buf: &mut Buffer) {
    let inner_w = usize::from(popup.width.saturating_sub(2));
    if inner_w < 10 {
        return;
    }
    let spans: StyledSpanLine = vec![
        (" ".to_string(), theme.rule()),
        ("Settings".to_string(), theme.primary_bold()),
        (" ".to_string(), theme.rule()),
    ];
    render_span_line_clipped(popup.x.saturating_add(1), popup.y, inner_w, &spans, buf);
}

fn render_popup_bottom_hints(
    popup: Rect,
    key_ctx: KeyContext,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    if popup.width < 4 || popup.height < 2 {
        return;
    }
    let y = popup.bottom().saturating_sub(1);
    let inner_w = usize::from(popup.width.saturating_sub(2));
    let trailing_rule = 1usize;
    let max_hint_w = inner_w.saturating_sub(trailing_rule.saturating_add(2));
    if max_hint_w == 0 {
        return;
    }
    let Some(segments) = select_hint_candidate_with(&DEFAULT_KEYMAP, key_ctx, inner_w, max_hint_w)
    else {
        return;
    };
    let rule = ctx.theme.rule();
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

fn render_full_popup_subview(
    text_area: Rect,
    sb_area: Rect,
    settings_tab: &mut SettingsTabState,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) -> bool {
    match &mut settings_tab.sub_view {
        SettingsSubView::KeyInput(input) => {
            render_key_input_subview(
                text_area,
                "Change API key",
                "OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA",
                input,
                keymap::hint_candidates(KeyContext::SettingsKeyInput, 0)[0],
                ctx,
                buf,
            );
            true
        }
        SettingsSubView::SonioxKeyInput(input) => {
            render_key_input_subview(
                text_area,
                "Soniox API key",
                "Used for Soniox captions and translation",
                input.key_line(),
                SONIOX_KEY_INPUT_HINTS,
                ctx,
                buf,
            );
            true
        }
        SettingsSubView::ModelPicker(picker) if picker.probe_both_then_apply() => {
            render_model_picker_with_ctx(text_area, Some(sb_area), picker, true, ctx, buf);
            let sb_rect = picker.scrollbar_rect();
            if sb_rect.height > 0 {
                settings_tab.list_scrollbar = ScrollbarMetrics {
                    rect: sb_rect,
                    total: picker.total_filtered_rows(),
                    viewport_h: usize::from(sb_rect.height),
                };
            }
            true
        }
        _ => false,
    }
}

fn record_dropdown_scrollbar(
    dst: &mut ScrollbarMetrics,
    placement: crate::screens::settings::dropdown::DropdownPlacement,
    total: usize,
) {
    if placement.scrollbar_rect.height > 0 {
        *dst = ScrollbarMetrics {
            rect: placement.scrollbar_rect,
            total,
            viewport_h: placement.visible_item_rows,
        };
    }
}

fn render_active_dropdown(
    bounds: Rect,
    anchor_row_y: u16,
    preferred_x: u16,
    settings_tab: &mut SettingsTabState,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    match &mut settings_tab.sub_view {
        SettingsSubView::CoachPicker(picker) => {
            let tabs = rtt_core::CoachTab::ALL.map(|t| t.label()).join("  ");
            let mut footer = vec![(
                picker.status_line(ctx.throbber, bounds.width.saturating_sub(4)),
                false,
            )];
            footer.extend(picker.problems().iter().map(|p| (p.clone(), false)));
            let view = DropdownView {
                anchor_row_y,
                items: &picker.rows,
                selected: Some(picker.selected),
                scroll_top: picker.scroll_top,
                header: Some(DropdownHeader {
                    prefix: &tabs,
                    query: "",
                    right_hint: "",
                }),
                footer_lines: &footer,
                empty_text: Some("No matches"),
            };
            let placement =
                render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
            picker.sync_scroll(placement.visible_item_rows);
            let rect = placement.item_rect;
            if rect.width > 0 {
                picker.render_tabs(
                    Rect::new(rect.x, rect.y - 1, rect.width, 1),
                    ctx.theme,
                    ctx.hit_map,
                    buf,
                );
            }
            for offset in 0..placement.visible_item_rows {
                picker.accent_seat(
                    picker.scroll_top + offset,
                    Rect::new(rect.x, rect.y + offset as u16, rect.width, 1),
                    ctx.theme,
                    buf,
                );
            }
            record_dropdown_scrollbar(
                &mut settings_tab.list_scrollbar,
                placement,
                picker.rows.len(),
            );
        }
        SettingsSubView::Dropdown(dropdown) => {
            let total = dropdown.items().len();
            let selected = (!dropdown.is_scroll_pinned())
                .then(|| dropdown.selected())
                .flatten();
            let view = DropdownView {
                anchor_row_y,
                items: dropdown.items(),
                selected,
                scroll_top: dropdown.scroll_top(),
                header: None,
                footer_lines: dropdown.footer_lines(),
                empty_text: Some("No options available"),
            };
            let placement =
                render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
            let _ = dropdown.sync_scroll(placement.visible_item_rows);
            record_dropdown_scrollbar(&mut settings_tab.list_scrollbar, placement, total);
        }
        SettingsSubView::ModelPicker(picker) => {
            let total = picker.dropdown_items().len();
            let view = DropdownView {
                anchor_row_y,
                items: picker.dropdown_items(),
                selected: (total > 0).then_some(picker.selected()),
                scroll_top: picker.scroll_top(),
                header: Some(DropdownHeader {
                    prefix: picker.dropdown_header_prefix(),
                    query: picker.filter_display(),
                    right_hint: "Type to filter",
                }),
                footer_lines: picker.dropdown_footer(),
                empty_text: Some("No matching models"),
            };
            let placement =
                render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
            let _ = picker.sync_scroll(placement.visible_item_rows, total);
            record_dropdown_scrollbar(&mut settings_tab.list_scrollbar, placement, total);
        }
        SettingsSubView::DestinationPicker(picker) => {
            let total = picker.dropdown_items().len();
            let view = DropdownView {
                anchor_row_y,
                items: picker.dropdown_items(),
                selected: (total > 0).then_some(picker.selected()),
                scroll_top: picker.scroll_top(),
                header: None,
                footer_lines: picker.dropdown_footer(),
                empty_text: None,
            };
            let placement =
                render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
            let _ = picker.sync_scroll(placement.visible_item_rows);
            record_dropdown_scrollbar(&mut settings_tab.list_scrollbar, placement, total);
        }
        SettingsSubView::ReviewMenu(menu) => {
            let total = menu.dropdown_items().len();
            let view = DropdownView {
                anchor_row_y,
                items: menu.dropdown_items(),
                selected: (total > 0).then_some(menu.selected()),
                scroll_top: 0,
                header: None,
                footer_lines: &[],
                empty_text: None,
            };
            let _ = render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
        }
        SettingsSubView::ReviewDbPicker(picker) => {
            let total = picker.dropdown_items().len();
            let selected = (!picker.is_scroll_pinned())
                .then(|| picker.selected())
                .flatten();
            let view = DropdownView {
                anchor_row_y,
                items: picker.dropdown_items(),
                selected,
                scroll_top: picker.scroll_top(),
                header: None,
                footer_lines: picker.dropdown_footer(),
                empty_text: Some("No Notion databases found"),
            };
            let placement =
                render_dropdown(bounds, preferred_x, &view, ctx.theme, ctx.hit_map, buf);
            let _ = picker.sync_scroll(placement.visible_item_rows);
            record_dropdown_scrollbar(&mut settings_tab.list_scrollbar, placement, total);
        }
        SettingsSubView::LoadingModels { .. } => {
            let _ = render_loading_dropdown(
                bounds,
                anchor_row_y,
                preferred_x,
                "Loading models…",
                ctx,
                buf,
            );
        }
        SettingsSubView::LoadingDestinations => {
            let _ = render_loading_dropdown(
                bounds,
                anchor_row_y,
                preferred_x,
                "Loading destinations…",
                ctx,
                buf,
            );
        }
        SettingsSubView::LoadingReviewDatabases { .. } => {
            let _ = render_loading_dropdown(
                bounds,
                anchor_row_y,
                preferred_x,
                "Loading databases…",
                ctx,
                buf,
            );
        }
        SettingsSubView::Overview
        | SettingsSubView::KeyInput(_)
        | SettingsSubView::SonioxKeyInput(_) => {}
    }
}

fn render_overview_body(
    text_area: Rect,
    sb_area: Rect,
    settings_tab: &mut SettingsTabState,
    view: &SettingsTabView<'_>,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) -> u16 {
    let (content_end_y, has_bottom_notice) =
        render_bottom_notice(text_area, settings_tab, ctx.theme, buf);

    let width = usize::from(text_area.width);
    let overview = build_overview_lines(settings_tab, view, ctx.theme, text_area.height);
    let version_line = format_version_line(view.app_version, view.exe_path_display, width);
    let viewport = OverviewViewport {
        text_area,
        sb_area,
        content_end_y,
        version_line,
        has_bottom_notice,
    };
    render_overview_viewport(viewport, settings_tab, overview, ctx, buf)
}

fn render_key_input_subview(
    text_area: Rect,
    title: &str,
    intro: &str,
    input: &crate::screens::settings::KeyInputState,
    hints: &'static [HintItem],
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    let primary_bold = ctx.theme.primary_bold();
    let muted = ctx.theme.muted();
    let mut y = text_area.y;
    let end_y = text_area.y.saturating_add(text_area.height);
    if y < end_y {
        let clipped = truncate_to_width(title, width);
        buf.set_stringn(text_area.x, y, &clipped, width, primary_bold);
        y = y.saturating_add(2);
    }
    for wrapped in wrap_text(intro, width) {
        if y < end_y {
            buf.set_stringn(text_area.x, y, &wrapped, width, muted);
            y = y.saturating_add(1);
        }
    }
    y = y.saturating_add(1);
    if y < end_y {
        let rem_h = end_y.saturating_sub(y).saturating_sub(2).max(1);
        let consumed = render_key_input_rows(
            Rect::new(text_area.x, y, text_area.width, rem_h),
            input,
            ctx.theme,
            ctx.throbber,
            buf,
        );
        y = y.saturating_add(consumed).saturating_add(1);
    }
    if y < end_y {
        let hint_y = end_y.saturating_sub(1);
        render_settings_subview_hints(
            text_area.x,
            hint_y,
            width,
            (KeyContext::SettingsKeyInput, hints),
            ctx.theme,
            ctx.hit_map,
            buf,
        );
    }
}

fn render_bottom_notice(
    text_area: Rect,
    settings_tab: &SettingsTabState,
    theme: Theme,
    buf: &mut Buffer,
) -> (u16, bool) {
    let width = usize::from(text_area.width);
    let end_y = text_area.y.saturating_add(text_area.height);
    let muted = theme.muted();
    let danger = theme.danger();

    let bottom_notice: Option<(String, Style)> = if settings_tab.pending_key_remove.is_some() {
        Some((KEY_REMOVE_CONFIRM_TEXT.to_string(), muted))
    } else {
        settings_tab.alert.as_ref().map(|alert| {
            (
                alert.text.clone(),
                if alert.is_error { danger } else { muted },
            )
        })
    };

    if let Some((ref msg, style)) = bottom_notice {
        if end_y > text_area.y {
            let notice_y = end_y.saturating_sub(1);
            let clipped = truncate_to_width(msg, width);
            buf.set_stringn(text_area.x, notice_y, &clipped, width, style);
            return (notice_y, true);
        }
        return (end_y, true);
    }
    (end_y, false)
}

fn row_value_style(selected: SettingsRow, row: SettingsRow, theme: Theme) -> Style {
    if row == selected {
        theme.primary_bold()
    } else {
        theme.body()
    }
}

fn build_overview_lines(
    settings_tab: &SettingsTabState,
    view: &SettingsTabView<'_>,
    theme: Theme,
    height: u16,
) -> OverviewLines {
    let mut out = OverviewLines {
        lines: Vec::with_capacity(usize::from(OVERVIEW_CONTENT_LINES)),
        selected_line_idx: 0,
        selected_section_idx: 0,
    };

    push_api_section_lines(&mut out, settings_tab, view.status, theme);
    // Keep Review and the version visible when only one spacer would force scrolling.
    if height + 1 != OVERVIEW_CONTENT_LINES {
        out.lines.push(OverviewLine::Plain(Vec::new()));
    }
    push_language_section_lines(&mut out, settings_tab, view, theme);
    out.lines.push(OverviewLine::Plain(Vec::new()));
    push_notes_section_lines(&mut out, settings_tab, view.status, theme);

    out
}

fn push_api_section_lines(
    out: &mut OverviewLines,
    settings_tab: &SettingsTabState,
    status: &SettingsStatus,
    theme: Theme,
) {
    let selected = settings_tab.selected_row;
    let primary_bold = theme.primary_bold();
    let muted = theme.muted();
    let row_val_style = |row: SettingsRow| row_value_style(selected, row, theme);

    let api_section_idx = out.lines.len();
    out.lines
        .push(OverviewLine::Plain(vec![("API".to_string(), muted)]));

    if selected == SettingsRow::Provider {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = api_section_idx;
    }
    let mut provider_spans: StyledSpanLine = vec![
        ("  Provider            ".to_string(), muted),
        (
            status.provider.label().to_string(),
            row_val_style(SettingsRow::Provider),
        ),
    ];
    if status.provider == Provider::Custom && !status.base_url.is_empty() {
        provider_spans.push((format!("   {}", status.base_url), muted));
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::Provider,
        provider_spans,
    ));

    if selected == SettingsRow::Key {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::Key,
        build_key_row_spans(status, selected, row_val_style, primary_bold, muted),
    ));

    if selected == SettingsRow::TranslateModel {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::TranslateModel,
        build_translate_model_spans(status, settings_tab, row_val_style, muted),
    ));

    if selected == SettingsRow::ReplyModel {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::ReplyModel,
        build_reply_model_spans(status, settings_tab, row_val_style, muted),
    ));
    if selected == SettingsRow::ReplyCoach {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    let coach = if status.reply_backend.is_cli() {
        status.reply_backend.short_label(&status.reply_model)
    } else {
        format!("API ({})", status.reply_model)
    };
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::ReplyCoach,
        vec![
            ("  Reply coach         ".into(), muted),
            (coach, row_val_style(SettingsRow::ReplyCoach)),
        ],
    ));
}

fn push_language_section_lines(
    out: &mut OverviewLines,
    settings_tab: &SettingsTabState,
    view: &SettingsTabView<'_>,
    theme: Theme,
) {
    let SettingsTabView {
        status,
        languages,
        translate_me,
        mic_mode,
        speaker_voices,
        ..
    } = *view;
    let selected = settings_tab.selected_row;
    let muted = theme.muted();
    let row_val_style = |row: SettingsRow| row_value_style(selected, row, theme);

    let lang_section_idx = out.lines.len();
    out.lines
        .push(OverviewLine::Plain(vec![("Language".to_string(), muted)]));

    if selected == SettingsRow::CaptionLocale {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = lang_section_idx;
    }
    let mut caption_spans: StyledSpanLine = vec![("  Caption language    ".to_string(), muted)];
    let caption_style = row_val_style(SettingsRow::CaptionLocale);
    match &languages.caption {
        _ if settings_tab.running_engine.is_streaming() => {
            caption_spans.push(("Auto".into(), caption_style))
        }
        CaptionLocaleState::Set(loc) => {
            caption_spans.push((loc.label().to_string(), caption_style))
        }
        CaptionLocaleState::Applying { to } => {
            caption_spans.push((format!("{}…", to.label()), caption_style));
        }
        CaptionLocaleState::NeedsRestart { to } => {
            caption_spans.push((to.label().to_string(), caption_style));
            caption_spans.push((" (restart Live Captions)".to_string(), muted));
        }
        CaptionLocaleState::Failed { to, .. } => {
            caption_spans.push((to.label().to_string(), caption_style));
            caption_spans.push((" (failed)".to_string(), theme.danger()));
        }
        CaptionLocaleState::Unknown => caption_spans.push(("-".to_string(), caption_style)),
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::CaptionLocale,
        caption_spans,
    ));

    if selected == SettingsRow::TargetLang {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::TargetLang,
        vec![
            ("  Translate to        ".to_string(), muted),
            (
                languages.target.label().to_string(),
                row_val_style(SettingsRow::TargetLang),
            ),
        ],
    ));

    if selected == SettingsRow::TranslateMe {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::TranslateMe,
        vec![
            ("  Translate my speech ".to_string(), muted),
            (
                if translate_me { "On" } else { "Off" }.to_string(),
                row_val_style(SettingsRow::TranslateMe),
            ),
        ],
    ));

    if selected == SettingsRow::SpeakerVoices {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    let mut voices_spans: StyledSpanLine = vec![
        ("  Speaker voices      ".to_string(), muted),
        (
            if speaker_voices.saved { "On" } else { "Off" }.to_string(),
            row_val_style(SettingsRow::SpeakerVoices),
        ),
    ];
    if speaker_voices.saved != speaker_voices.running {
        voices_spans.push((" (next launch)".to_string(), muted));
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::SpeakerVoices,
        voices_spans,
    ));

    if selected == SettingsRow::CaptionEngine {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.selected_line_idx;
    }
    let mut spans = vec![
        ("  Caption engine      ".into(), muted),
        (
            settings_tab.saved_engine.label().into(),
            row_val_style(SettingsRow::CaptionEngine),
        ),
    ];
    if settings_tab.saved_engine != settings_tab.running_engine {
        spans.push((" (next launch)".into(), muted));
    }
    out.lines
        .push(OverviewLine::SettingsRow(SettingsRow::CaptionEngine, spans));

    let mic_label = match mic_mode {
        MicMode::Off => "Off",
        MicMode::Record => "Record",
        MicMode::Transcribe => "Me (1 speaker)",
        MicMode::Room => "Room (multi)",
    };
    let soniox_key = match &status.soniox_key {
        Some(hint) => {
            let origin = match hint.origin {
                KeyOrigin::Stored => "Saved",
                KeyOrigin::EnvVar => "Env",
            };
            format!("{origin} (…{})", hint.last4)
        }
        None => "Not set".to_string(),
    };
    let translator = if status.soniox_native_translate {
        "Native"
    } else {
        "LLM"
    };
    for (row, label, value) in [
        (SettingsRow::MicMode, "Mic mode", mic_label.to_string()),
        (SettingsRow::SonioxKey, "Soniox key", soniox_key),
        (
            SettingsRow::SonioxTranslate,
            "Soniox translate",
            translator.to_string(),
        ),
    ] {
        if selected == row {
            out.selected_line_idx = out.lines.len();
            out.selected_section_idx = out.lines.len();
        }
        out.lines.push(OverviewLine::SettingsRow(
            row,
            vec![
                (format!("  {label:<20}"), muted),
                (value, row_val_style(row)),
            ],
        ));
    }
}

fn push_notes_section_lines(
    out: &mut OverviewLines,
    settings_tab: &SettingsTabState,
    status: &SettingsStatus,
    theme: Theme,
) {
    let selected = settings_tab.selected_row;
    let muted = theme.muted();
    let row_val_style = |row: SettingsRow| row_value_style(selected, row, theme);

    let notes_section_idx = out.lines.len();
    out.lines
        .push(OverviewLine::Plain(vec![("Notes".to_string(), muted)]));

    if selected == SettingsRow::NotesEnabled {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = notes_section_idx;
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesEnabled,
        vec![
            ("  Live notes          ".to_string(), muted),
            (
                if status.notes_enabled { "On" } else { "Off" }.to_string(),
                row_val_style(SettingsRow::NotesEnabled),
            ),
        ],
    ));

    if selected == SettingsRow::NotesModel {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    let notes_model_display = if status.notes_model.trim().is_empty() {
        SAME_AS_TRANSLATION_LABEL.to_string()
    } else {
        status.notes_model.clone()
    };
    let mut notes_model_spans: StyledSpanLine = vec![
        ("  Notes model         ".to_string(), muted),
        (notes_model_display, row_val_style(SettingsRow::NotesModel)),
    ];
    if !status.notes_model.trim().is_empty() {
        if let Some((ref model, ms)) = settings_tab.notes_probe {
            if model == &status.notes_model {
                notes_model_spans.push((format!("   {}", format_probe_seconds(ms)), muted));
            }
        }
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesModel,
        notes_model_spans,
    ));

    if selected == SettingsRow::NotesExport {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesExport,
        vec![
            ("  Export to           ".to_string(), muted),
            (
                status.notes_export.label(),
                row_val_style(SettingsRow::NotesExport),
            ),
        ],
    ));

    if selected == SettingsRow::NotesReview {
        out.selected_line_idx = out.lines.len();
        out.selected_section_idx = out.lines.len();
    }
    out.lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesReview,
        vec![
            ("  Review              ".to_string(), muted),
            (
                format_review_setting_value(status.notes_review, &status.notes_export),
                row_val_style(SettingsRow::NotesReview),
            ),
        ],
    ));
}

fn format_version_line(app_version: &str, exe_path_display: &str, width: usize) -> String {
    let prefix = format!("rtt {app_version}");
    if exe_path_display.is_empty() {
        prefix
    } else {
        let prefix_sep = format!("{prefix} · ");
        let prefix_w = display_width(&prefix_sep);
        if width > prefix_w {
            let clipped_path = middle_truncate_path(exe_path_display, width - prefix_w);
            format!("{prefix_sep}{clipped_path}")
        } else {
            truncate_to_width(&prefix, width)
        }
    }
}

struct OverviewViewport {
    text_area: Rect,
    sb_area: Rect,
    content_end_y: u16,
    version_line: String,
    has_bottom_notice: bool,
}

fn render_overview_viewport(
    viewport: OverviewViewport,
    settings_tab: &mut SettingsTabState,
    mut overview: OverviewLines,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) -> u16 {
    let OverviewViewport {
        text_area,
        sb_area,
        content_end_y,
        version_line,
        has_bottom_notice,
    } = viewport;
    let width = usize::from(text_area.width);
    let muted = ctx.theme.muted();
    let is_overview = matches!(settings_tab.sub_view, SettingsSubView::Overview);
    let selected_row = settings_tab.selected_row;

    let avail_h = usize::from(content_end_y.saturating_sub(text_area.y));
    if avail_h == 0 {
        return text_area.y;
    }

    let viewport_h = if overview.lines.len().saturating_add(2) <= avail_h {
        overview.lines.push(OverviewLine::Plain(Vec::new()));
        overview
            .lines
            .push(OverviewLine::Plain(vec![(version_line, muted)]));
        avail_h
    } else if !has_bottom_notice && avail_h >= 2 {
        let ver_y = content_end_y.saturating_sub(1);
        buf.set_stringn(text_area.x, ver_y, &version_line, width, muted);
        avail_h.saturating_sub(1)
    } else {
        avail_h
    };

    let total = overview.lines.len();
    let max_scroll = total.saturating_sub(viewport_h);
    let mut scroll_top = settings_tab.overview_scroll_top.min(max_scroll);
    if !settings_tab.overview_scroll_pinned {
        if overview.selected_section_idx < scroll_top {
            scroll_top = overview.selected_section_idx;
        }
        if overview.selected_line_idx < scroll_top {
            scroll_top = overview.selected_line_idx;
        } else if overview.selected_line_idx >= scroll_top.saturating_add(viewport_h) {
            scroll_top = overview
                .selected_line_idx
                .saturating_add(1)
                .saturating_sub(viewport_h);
        }
    }
    scroll_top = scroll_top.min(max_scroll);
    settings_tab.overview_scroll_top = scroll_top;

    let mut anchor_row_y = text_area.y;
    for (row_offset, line) in overview
        .lines
        .iter()
        .skip(scroll_top)
        .take(viewport_h)
        .enumerate()
    {
        let y = text_area.y.saturating_add(row_offset as u16);
        match line {
            OverviewLine::Plain(spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
            }
            OverviewLine::SettingsRow(row, spans) => {
                if *row == selected_row {
                    anchor_row_y = y;
                }
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
                if is_overview {
                    ctx.hit_map.push(
                        Rect::new(text_area.x, y, text_area.width, 1),
                        HitTarget::SettingsRow(row.index()),
                    );
                }
            }
        }
    }

    if total > viewport_h {
        let sb_rect = Rect::new(sb_area.x, text_area.y, 1, viewport_h as u16);
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(viewport_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(ctx.theme.rule());
        StatefulWidget::render(scrollbar, sb_rect, buf, &mut sb_state);
        if is_overview {
            ctx.hit_map
                .push(sb_rect, HitTarget::Scrollbar(ScrollTarget::SettingsPopup));
            settings_tab.overview_scrollbar = ScrollbarMetrics {
                rect: sb_rect,
                total,
                viewport_h,
            };
        }
    }

    anchor_row_y
}

fn build_key_row_spans(
    status: &SettingsStatus,
    selected: SettingsRow,
    row_val_style: impl Fn(SettingsRow) -> Style,
    primary_bold: Style,
    muted: Style,
) -> StyledSpanLine {
    let key_style = row_val_style(SettingsRow::Key);
    match &status.key {
        Some(hint) => {
            let origin_label = match hint.origin {
                KeyOrigin::Stored => "Credential Manager",
                KeyOrigin::EnvVar => "Environment variable OPENAI_API_KEY",
            };
            vec![
                ("  Key                 ".to_string(), muted),
                (format!("…{}", hint.last4), key_style),
                (format!("   {origin_label}"), muted),
            ]
        }
        None => vec![
            ("  Key                 ".to_string(), muted),
            (
                "None".to_string(),
                if selected == SettingsRow::Key {
                    primary_bold
                } else {
                    muted
                },
            ),
        ],
    }
}

fn build_translate_model_spans(
    status: &SettingsStatus,
    settings_tab: &SettingsTabState,
    row_val_style: impl Fn(SettingsRow) -> Style,
    muted: Style,
) -> StyledSpanLine {
    let mut spans: StyledSpanLine = vec![
        ("  Translation model   ".to_string(), muted),
        (
            status.translate_model.clone(),
            row_val_style(SettingsRow::TranslateModel),
        ),
    ];
    if let Some((ref model, ms)) = settings_tab.translate_probe {
        if model == &status.translate_model {
            spans.push((format!("   {}", format_probe_seconds(ms)), muted));
        }
    }
    spans
}

fn build_reply_model_spans(
    status: &SettingsStatus,
    settings_tab: &SettingsTabState,
    row_val_style: impl Fn(SettingsRow) -> Style,
    muted: Style,
) -> StyledSpanLine {
    let mut spans: StyledSpanLine = vec![
        ("  Reply model         ".to_string(), muted),
        (
            status.reply_model.clone(),
            row_val_style(SettingsRow::ReplyModel),
        ),
    ];
    if let Some((ref model, ms)) = settings_tab.reply_probe {
        if model == &status.reply_model {
            spans.push((format!("   {}", format_probe_seconds(ms)), muted));
        }
    }
    spans
}
