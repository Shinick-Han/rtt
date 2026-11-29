//! Settings tab overview rendering and shared settings render helpers.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::{CaptionLocale, ModelPurpose, Provider};
use rtt_session_core::{CaptionLocaleState, KeyOrigin, LanguageStatus, SettingsStatus};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::hit::{HitMap, HitTarget};
use crate::screens::settings::destination_picker::render_destination_picker;
use crate::screens::settings::key_input::render_key_input_rows;
use crate::screens::settings::model_picker::{
    format_probe_seconds, render_inline_model_subview, render_model_picker, ModelPickerState,
};
use crate::screens::settings::review_db_picker::render_review_db_picker;
use crate::screens::settings::review_menu::render_review_menu;
use crate::screens::settings::{
    format_review_setting_value, SettingsRow, SettingsSubView, SettingsTabState,
    KEY_REMOVE_CONFIRM_TEXT, SAME_AS_TRANSLATION_LABEL,
};
use crate::state::LangPanelRow;
use crate::theme::Theme;
use crate::wrap::{
    display_width, middle_truncate_path, render_span_line_clipped, truncate_to_width, wrap_text,
};

// ---- Shared rendering helpers (U-2, U-3, U-4) ----

pub(crate) type StyledSpanLine = Vec<(String, Style)>;
pub(crate) type HitSpanLine = Vec<(String, Style, Option<HitTarget>)>;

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

/// Renders the Settings tab content (`onboard-plan` U-4, `notes-plan` N-U5/N-U6, `review-plan` R-19) inside the frame content area.
#[allow(clippy::too_many_arguments)]
pub fn render_settings_tab_content(
    text_area: Rect,
    sb_area: Rect,
    settings_tab: &mut SettingsTabState,
    status: &SettingsStatus,
    languages: &LanguageStatus,
    app_version: &str,
    exe_path_display: &str,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    let width = usize::from(text_area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();

    // Full-pane sub-views: API key input, onboarding-style model picker, Notes model picker/loader,
    // and Export destination picker/loader.
    match &mut settings_tab.sub_view {
        SettingsSubView::KeyInput(input) => {
            let mut y = text_area.y;
            let end_y = text_area.y.saturating_add(text_area.height);
            if y < end_y {
                let clipped = truncate_to_width("Change API key", width);
                buf.set_stringn(text_area.x, y, &clipped, width, primary_bold);
                y = y.saturating_add(2);
            }
            for wrapped in wrap_text(
                "OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA",
                width,
            ) {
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
                    theme,
                    throbber_state,
                    buf,
                );
                y = y.saturating_add(consumed).saturating_add(1);
            }
            if y < end_y {
                let hint_y = end_y.saturating_sub(1);
                let hints: HitSpanLine = vec![
                    (
                        "Enter".to_string(),
                        body,
                        Some(HitTarget::Key(KeyCode::Enter)),
                    ),
                    (
                        " OK".to_string(),
                        muted,
                        Some(HitTarget::Key(KeyCode::Enter)),
                    ),
                    ("   ".to_string(), muted, None),
                    ("←".to_string(), body, Some(HitTarget::Key(KeyCode::Left))),
                    ("→".to_string(), body, Some(HitTarget::Key(KeyCode::Right))),
                    (" Provider   ".to_string(), muted, None),
                    ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
                    (
                        " Cancel".to_string(),
                        muted,
                        Some(HitTarget::Key(KeyCode::Esc)),
                    ),
                ];
                render_span_line_clipped_with_hits(
                    text_area.x,
                    hint_y,
                    width,
                    &hints,
                    hit_map,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::ModelPicker(picker)
            if picker.probe_both_then_apply() || picker.purpose() == ModelPurpose::Notes =>
        {
            render_model_picker(
                text_area,
                Some(sb_area),
                picker,
                true,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
            return;
        }
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Notes,
        } => {
            let clipped = truncate_to_width("Notes model", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading models…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::LoadingDestinations => {
            let clipped = truncate_to_width("Export to", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading destinations…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::DestinationPicker(picker) => {
            render_destination_picker(text_area, Some(sb_area), picker, theme, hit_map, buf);
            return;
        }
        SettingsSubView::ReviewMenu(menu) => {
            render_review_menu(text_area, menu, theme, hit_map, buf);
            return;
        }
        SettingsSubView::LoadingReviewDatabases { .. } => {
            let clipped = truncate_to_width("Review database", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading databases…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::ReviewDbPicker(picker) => {
            render_review_db_picker(text_area, Some(sb_area), picker, theme, hit_map, buf);
            return;
        }
        _ => {}
    }

    let selected = settings_tab.selected_row;
    let end_y = text_area.y.saturating_add(text_area.height);

    // Reserve 1 bottom row for alert / delete confirm if present.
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

    let content_end_y = if let Some((ref msg, style)) = bottom_notice {
        if end_y > text_area.y {
            let notice_y = end_y.saturating_sub(1);
            let clipped = truncate_to_width(msg, width);
            buf.set_stringn(text_area.x, notice_y, &clipped, width, style);
            notice_y
        } else {
            end_y
        }
    } else {
        end_y
    };

    let row_val_style = |row: SettingsRow| -> Style {
        if row == selected {
            primary_bold
        } else {
            body
        }
    };

    // Preserve existing inline expansion directly under Translation model / Reply model.
    let expand_under_translate = matches!(
        &settings_tab.sub_view,
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Translate
        } | SettingsSubView::ModelPicker(ModelPickerState {
            purpose: ModelPurpose::Translate,
            ..
        })
    );
    let expand_under_reply = matches!(
        &settings_tab.sub_view,
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Reply
        } | SettingsSubView::ModelPicker(ModelPickerState {
            purpose: ModelPurpose::Reply,
            ..
        })
    );

    if expand_under_translate || expand_under_reply {
        let mut y = text_area.y;
        if y < content_end_y {
            buf.set_stringn(text_area.x, y, "API", width, muted);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let mut spans: StyledSpanLine = vec![
                ("  Provider            ".to_string(), muted),
                (
                    status.provider.label().to_string(),
                    row_val_style(SettingsRow::Provider),
                ),
            ];
            if status.provider == Provider::Custom && !status.base_url.is_empty() {
                spans.push((format!("   {}", status.base_url), muted));
            }
            render_span_line_clipped(text_area.x, y, width, &spans, buf);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let key_spans =
                build_key_row_spans(status, selected, row_val_style, primary_bold, muted);
            render_span_line_clipped(text_area.x, y, width, &key_spans, buf);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let translate_spans =
                build_translate_model_spans(status, settings_tab, row_val_style, muted);
            render_span_line_clipped(text_area.x, y, width, &translate_spans, buf);
            y = y.saturating_add(1);
        }
        if expand_under_translate && y < content_end_y {
            render_inline_model_subview(
                text_area,
                sb_area,
                y,
                content_end_y,
                &mut settings_tab.sub_view,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
            return;
        }
        if y < content_end_y {
            let reply_spans = build_reply_model_spans(status, settings_tab, row_val_style, muted);
            render_span_line_clipped(text_area.x, y, width, &reply_spans, buf);
            y = y.saturating_add(1);
        }
        if expand_under_reply && y < content_end_y {
            render_inline_model_subview(
                text_area,
                sb_area,
                y,
                content_end_y,
                &mut settings_tab.sub_view,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
        }
        return;
    }

    // Build virtual overview lines for scrollable rendering (fits all rows at 80x24 and scrolls at 52x16, N-U6).
    enum OverviewLine {
        Plain(StyledSpanLine),
        SettingsRow(SettingsRow, StyledSpanLine),
        HitSpans(HitSpanLine),
    }

    let is_overview = matches!(settings_tab.sub_view, SettingsSubView::Overview);
    let mut lines: Vec<OverviewLine> = Vec::with_capacity(18);
    let mut selected_line_idx: usize = 0;
    let mut selected_section_idx: usize = 0;

    // Section: API
    let api_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("API".to_string(), muted)]));

    if selected == SettingsRow::Provider {
        selected_line_idx = lines.len();
        selected_section_idx = api_section_idx;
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
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::Provider,
        provider_spans,
    ));

    if selected == SettingsRow::Key {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::Key,
        build_key_row_spans(status, selected, row_val_style, primary_bold, muted),
    ));

    if selected == SettingsRow::TranslateModel {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::TranslateModel,
        build_translate_model_spans(status, settings_tab, row_val_style, muted),
    ));

    if selected == SettingsRow::ReplyModel {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::ReplyModel,
        build_reply_model_spans(status, settings_tab, row_val_style, muted),
    ));

    // Blank spacer before Language section
    lines.push(OverviewLine::Plain(Vec::new()));

    // Section: Language
    let lang_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("Language".to_string(), muted)]));

    if selected == SettingsRow::CaptionLocale {
        selected_line_idx = lines.len();
        selected_section_idx = lang_section_idx;
    }
    {
        let editing_caption = matches!(
            settings_tab.sub_view,
            SettingsSubView::LangEdit {
                row: LangPanelRow::Caption,
                ..
            }
        );
        let caption_text = if let SettingsSubView::LangEdit {
            row: LangPanelRow::Caption,
            selected_caption,
            ..
        } = settings_tab.sub_view
        {
            selected_caption
                .map(CaptionLocale::label)
                .unwrap_or("-")
                .to_string()
        } else {
            match &languages.caption {
                CaptionLocaleState::Set(loc) => loc.label().to_string(),
                CaptionLocaleState::Applying { to } => format!("{}…", to.label()),
                CaptionLocaleState::NeedsRestart { to } | CaptionLocaleState::Failed { to, .. } => {
                    to.label().to_string()
                }
                CaptionLocaleState::Unknown => "-".to_string(),
            }
        };
        if editing_caption {
            lines.push(OverviewLine::HitSpans(vec![
                ("  Caption language    ".to_string(), muted, None),
                ("← ".to_string(), muted, Some(HitTarget::Key(KeyCode::Left))),
                (
                    caption_text,
                    primary_bold,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
                (
                    " →".to_string(),
                    muted,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
            ]));
        } else {
            lines.push(OverviewLine::SettingsRow(
                SettingsRow::CaptionLocale,
                vec![
                    ("  Caption language    ".to_string(), muted),
                    (caption_text, row_val_style(SettingsRow::CaptionLocale)),
                ],
            ));
        }
    }

    if selected == SettingsRow::TargetLang {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    {
        let editing_target = matches!(
            settings_tab.sub_view,
            SettingsSubView::LangEdit {
                row: LangPanelRow::Target,
                ..
            }
        );
        let target_label = if let SettingsSubView::LangEdit {
            row: LangPanelRow::Target,
            selected_target,
            ..
        } = settings_tab.sub_view
        {
            selected_target.label()
        } else {
            languages.target.label()
        };
        if editing_target {
            lines.push(OverviewLine::HitSpans(vec![
                ("  Translate to        ".to_string(), muted, None),
                ("← ".to_string(), muted, Some(HitTarget::Key(KeyCode::Left))),
                (
                    target_label.to_string(),
                    primary_bold,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
                (
                    " →".to_string(),
                    muted,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
            ]));
        } else {
            lines.push(OverviewLine::SettingsRow(
                SettingsRow::TargetLang,
                vec![
                    ("  Translate to        ".to_string(), muted),
                    (
                        target_label.to_string(),
                        row_val_style(SettingsRow::TargetLang),
                    ),
                ],
            ));
        }
    }

    // Optional speech-pack note when editing caption locale with <= 1 installed packs
    if matches!(
        settings_tab.sub_view,
        SettingsSubView::LangEdit {
            row: LangPanelRow::Caption,
            ..
        }
    ) && languages.installed.len() <= 1
    {
        let wrap_w = width.saturating_sub(2).max(1);
        for line in wrap_text(
            "Other languages appear after you install their speech language pack in Windows Settings",
            wrap_w,
        ) {
            lines.push(OverviewLine::Plain(vec![(format!("  {line}"), muted)]));
        }
    }

    // Blank spacer before Notes section
    lines.push(OverviewLine::Plain(Vec::new()));

    // Section: Notes (N-C10, N-U5)
    let notes_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("Notes".to_string(), muted)]));

    if selected == SettingsRow::NotesEnabled {
        selected_line_idx = lines.len();
        selected_section_idx = notes_section_idx;
    }
    lines.push(OverviewLine::SettingsRow(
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
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    {
        let notes_model_display = if status.notes_model.trim().is_empty() {
            SAME_AS_TRANSLATION_LABEL.to_string()
        } else {
            status.notes_model.clone()
        };
        let mut spans: StyledSpanLine = vec![
            ("  Notes model         ".to_string(), muted),
            (notes_model_display, row_val_style(SettingsRow::NotesModel)),
        ];
        if !status.notes_model.trim().is_empty() {
            if let Some((ref model, ms)) = settings_tab.notes_probe {
                if model == &status.notes_model {
                    spans.push((format!("   {}", format_probe_seconds(ms)), muted));
                }
            }
        }
        lines.push(OverviewLine::SettingsRow(SettingsRow::NotesModel, spans));
    }

    if selected == SettingsRow::NotesExport {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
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
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesReview,
        vec![
            ("  Review              ".to_string(), muted),
            (
                format_review_setting_value(status.notes_review, &status.notes_export),
                row_val_style(SettingsRow::NotesReview),
            ),
        ],
    ));

    // Version / install path line: "rtt <ver> · C:\...\rtt.exe"
    let prefix = format!("rtt {app_version}");
    let version_line = if exe_path_display.is_empty() {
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
    };

    let avail_h = usize::from(content_end_y.saturating_sub(text_area.y));
    if avail_h == 0 {
        return;
    }

    // When everything fits comfortably (e.g. 80x24), place blank spacer + version line below Notes.
    // On tight viewports (e.g. 80x16, 52x16), pin the version line on the bottom row (when no
    // bottom alert is active) and scroll the settings rows above it so the selected row is visible.
    let viewport_h = if lines.len().saturating_add(2) <= avail_h {
        lines.push(OverviewLine::Plain(Vec::new()));
        lines.push(OverviewLine::Plain(vec![(version_line, muted)]));
        avail_h
    } else if bottom_notice.is_none() && avail_h >= 2 {
        let ver_y = content_end_y.saturating_sub(1);
        buf.set_stringn(text_area.x, ver_y, &version_line, width, muted);
        avail_h.saturating_sub(1)
    } else {
        avail_h
    };

    let total = lines.len();
    let max_scroll = total.saturating_sub(viewport_h);
    let mut scroll_top = settings_tab.overview_scroll_top.min(max_scroll);
    if selected_section_idx < scroll_top {
        scroll_top = selected_section_idx;
    }
    if selected_line_idx < scroll_top {
        scroll_top = selected_line_idx;
    } else if selected_line_idx >= scroll_top.saturating_add(viewport_h) {
        scroll_top = selected_line_idx
            .saturating_add(1)
            .saturating_sub(viewport_h);
    }
    scroll_top = scroll_top.min(max_scroll);
    settings_tab.overview_scroll_top = scroll_top;

    for (row_offset, line) in lines.iter().skip(scroll_top).take(viewport_h).enumerate() {
        let y = text_area.y.saturating_add(row_offset as u16);
        match line {
            OverviewLine::Plain(spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
            }
            OverviewLine::SettingsRow(row, spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
                if is_overview {
                    hit_map.push(
                        Rect::new(text_area.x, y, text_area.width, 1),
                        HitTarget::SettingsRow(row.index()),
                    );
                }
            }
            OverviewLine::HitSpans(spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped_with_hits(text_area.x, y, width, spans, hit_map, buf);
                }
            }
        }
    }

    if total > viewport_h {
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(viewport_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(theme.rule());
        StatefulWidget::render(
            scrollbar,
            Rect::new(sb_area.x, text_area.y, 1, viewport_h as u16),
            buf,
            &mut sb_state,
        );
    }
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
