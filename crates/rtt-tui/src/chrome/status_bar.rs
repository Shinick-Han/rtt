//! Outer bottom status bar rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_session_core::{CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode};

use crate::chrome::{render_hit_span_line_clipped, HitStyledSpanLine, StyledSpanLine};
use crate::hit::{HitMap, HitTarget};
use crate::key_config::RuntimeKeymap;
use crate::keymap::{BindingId, GlobalBinding, KeyContext};
use crate::screens::live::keys::LiveBinding;
use crate::state::{
    format_elapsed_hms, format_level_meter, DisplayMode, RecordingBadge, COPIED_LABEL,
};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width};

fn build_mode_with_lang_spans(
    mode: DisplayMode,
    languages: &LanguageStatus,
    theme: Theme,
    mode_hit: Option<HitTarget>,
    lang_hit: Option<HitTarget>,
) -> Option<(HitStyledSpanLine, usize)> {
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
                        (mode_label.to_string(), style, mode_hit),
                        (" ".to_string(), style, None),
                        (lang_text, style, lang_hit),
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
                        (mode_label.to_string(), body, mode_hit),
                        (" ".to_string(), body, None),
                        (lang_text, body, lang_hit),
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
                            (mode_label.to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            (p2, muted, lang_hit),
                            (p3, body, lang_hit),
                        ],
                        w,
                    ))
                }
                DisplayMode::Transcribe => {
                    let w = mode_w.saturating_add(1).saturating_add(display_width(&p2));
                    Some((
                        vec![
                            (mode_label.to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            (p2, muted, lang_hit),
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
                            (mode_label.to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            (p2, muted, lang_hit),
                            (p3, body, lang_hit),
                        ],
                        w,
                    ))
                }
                DisplayMode::Transcribe => {
                    let w = mode_w.saturating_add(1).saturating_add(display_width(&p2));
                    Some((
                        vec![
                            (mode_label.to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            (p2, muted, lang_hit),
                        ],
                        w,
                    ))
                }
                DisplayMode::RecordOnly => None,
            }
        }
    }
}

/// Bundled inputs for [`render_status_bar`].
pub(crate) struct StatusBarState<'a> {
    pub(crate) recording: Option<&'a RecordingBadge>,
    pub(crate) mode: DisplayMode,
    pub(crate) languages: &'a LanguageStatus,
    pub(crate) mic_mode: MicMode,
    pub(crate) mic_captions: &'a MicCaptionsState,
    pub(crate) pending_reviews: usize,
    pub(crate) cost_text: &'a str,
    pub(crate) copied_notice: bool,
    pub(crate) keymap: &'a RuntimeKeymap,
}

type MeasuredSpans = (HitStyledSpanLine, usize);

struct StatusRightCandidates {
    has_review: bool,
    mode_only: MeasuredSpans,
    full_with_lang_review: Option<MeasuredSpans>,
    full_with_lang: Option<MeasuredSpans>,
    full_with_review: Option<MeasuredSpans>,
    full: MeasuredSpans,
    no_cost: Option<MeasuredSpans>,
}

fn build_mic_segment(
    mode: DisplayMode,
    mic_mode: MicMode,
    mic_captions: &MicCaptionsState,
    theme: Theme,
) -> Option<(&'static str, Style)> {
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();
    match mic_mode {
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
    }
}

fn build_right_entry(
    prefix: &MeasuredSpans,
    mic: Option<(&'static str, Style, usize)>,
    mic_hit: Option<HitTarget>,
    review: Option<(&str, usize)>,
    cost: Option<(&str, usize)>,
    muted: Style,
) -> MeasuredSpans {
    let mut spans = prefix.0.clone();
    let mut w = prefix.1;
    if let Some((mic_label, mic_style, mic_w)) = mic {
        spans.push((" · ".to_string(), muted, None));
        spans.push((mic_label.to_string(), mic_style, mic_hit));
        w = w.saturating_add(3).saturating_add(mic_w);
    }
    if let Some((rev, rev_w)) = review {
        spans.push((" · ".to_string(), muted, None));
        spans.push((rev.to_string(), muted, None));
        w = w.saturating_add(3).saturating_add(rev_w);
    }
    if let Some((cost_text, cost_w)) = cost {
        spans.push((" · ".to_string(), muted, None));
        spans.push((cost_text.to_string(), muted, None));
        w = w.saturating_add(3).saturating_add(cost_w);
    }
    (spans, w)
}

fn build_right_candidates(bar: &StatusBarState<'_>, theme: Theme) -> StatusRightCandidates {
    let mode_hit = bar.keymap.click_target(
        KeyContext::Global,
        BindingId::Global(GlobalBinding::CycleMode),
    );
    let lang_hit = bar.keymap.click_target(
        KeyContext::LiveIdle,
        BindingId::Live(LiveBinding::LangPanel),
    );
    let mic_hit = bar.keymap.click_target(
        KeyContext::Global,
        BindingId::Global(GlobalBinding::CycleMic),
    );

    let body = theme.body();
    let muted = theme.muted();
    let mode_label = bar.mode.label();
    let mode_w = display_width(mode_label);
    let mic = build_mic_segment(bar.mode, bar.mic_mode, bar.mic_captions, theme)
        .map(|(label, style)| (label, style, display_width(label)));
    let mode_lang = build_mode_with_lang_spans(bar.mode, bar.languages, theme, mode_hit, lang_hit);
    let cost = (bar.cost_text, display_width(bar.cost_text));
    let review_label =
        (bar.pending_reviews > 0).then(|| format!("{} in review", bar.pending_reviews));
    let review = review_label.as_deref().map(|rev| (rev, display_width(rev)));

    let mode_only: MeasuredSpans = (vec![(mode_label.to_string(), body, mode_hit)], mode_w);
    let full_with_lang_review = review.and_then(|rev| {
        mode_lang
            .as_ref()
            .map(|ml| build_right_entry(ml, mic, mic_hit, Some(rev), Some(cost), muted))
    });
    let full_with_lang = mode_lang
        .as_ref()
        .map(|ml| build_right_entry(ml, mic, mic_hit, None, Some(cost), muted));
    let full_with_review =
        review.map(|rev| build_right_entry(&mode_only, mic, mic_hit, Some(rev), Some(cost), muted));
    let full = build_right_entry(&mode_only, mic, mic_hit, None, Some(cost), muted);
    let no_cost = mic.map(|m| build_right_entry(&mode_only, Some(m), mic_hit, None, None, muted));

    StatusRightCandidates {
        has_review: review_label.is_some(),
        mode_only,
        full_with_lang_review,
        full_with_lang,
        full_with_review,
        full,
        no_cost,
    }
}

fn select_idle_right(right: &StatusRightCandidates, width: usize) -> (&HitStyledSpanLine, usize) {
    if let Some((ref flr_spans, flr_w)) = right
        .full_with_lang_review
        .as_ref()
        .filter(|(_, w)| *w <= width)
    {
        (flr_spans, *flr_w)
    } else if let Some((ref fr_spans, fr_w)) =
        right.full_with_review.as_ref().filter(|(_, w)| *w <= width)
    {
        (fr_spans, *fr_w)
    } else if !right.has_review
        && right
            .full_with_lang
            .as_ref()
            .is_some_and(|(_, w)| *w <= width)
    {
        let (ref fl_spans, fl_w) = right.full_with_lang.as_ref().expect("checked");
        (fl_spans, *fl_w)
    } else if right.full.1 <= width {
        (&right.full.0, right.full.1)
    } else if let Some((ref nc_spans, nc_w)) = right.no_cost {
        if nc_w <= width {
            (nc_spans, nc_w)
        } else {
            (&right.mode_only.0, right.mode_only.1.min(width))
        }
    } else {
        (&right.mode_only.0, right.mode_only.1.min(width))
    }
}

fn append_recording_name(
    left: &mut StyledSpanLine,
    name: &str,
    name_w: usize,
    spare: usize,
    muted: Style,
) {
    if !name.is_empty() && spare >= 2 {
        let name_budget = spare.saturating_sub(2);
        if name_w <= name_budget {
            left.push(("  ".to_string(), muted));
            left.push((name.to_string(), muted));
        } else if name_budget >= 2 {
            let trimmed = truncate_to_width(name, name_budget.saturating_sub(1));
            if !trimmed.is_empty() {
                left.push(("  ".to_string(), muted));
                left.push((format!("{trimmed}…"), muted));
            }
        }
    }
}

fn layout_recording_status<'a>(
    badge: &RecordingBadge,
    right: &'a StatusRightCandidates,
    width: usize,
    theme: Theme,
) -> (StyledSpanLine, &'a HitStyledSpanLine, usize) {
    let body = theme.body();
    let muted = theme.muted();
    let rec_style = theme.recording();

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
    let right_full_w = right.full.1;

    let (chosen_right, chosen_right_w): (&HitStyledSpanLine, usize) =
        if let Some((ref flr_spans, flr_w)) = right
            .full_with_lang_review
            .as_ref()
            .filter(|(_, w)| full_left_w.saturating_add(1).saturating_add(*w) <= width)
        {
            left_spans.push((dual_level_str.unwrap_or(single_level_str), muted));
            if !badge.name.is_empty() {
                left_spans.push(("  ".to_string(), muted));
                left_spans.push((badge.name.clone(), muted));
            }
            (flr_spans, *flr_w)
        } else if !right.has_review
            && right.full_with_lang.as_ref().is_some_and(|(_, fl_w)| {
                full_left_w.saturating_add(1).saturating_add(*fl_w) <= width
            })
        {
            let (ref fl_spans, fl_w) = right.full_with_lang.as_ref().expect("checked");
            left_spans.push((dual_level_str.unwrap_or(single_level_str), muted));
            if !badge.name.is_empty() {
                left_spans.push(("  ".to_string(), muted));
                left_spans.push((badge.name.clone(), muted));
            }
            (fl_spans, *fl_w)
        } else if let Some((ref fr_spans, fr_w)) =
            right.full_with_review.as_ref().filter(|(_, w)| {
                core_w
                    .saturating_add(best_meter_w)
                    .saturating_add(1)
                    .saturating_add(*w)
                    <= width
            })
        {
            left_spans.push((dual_level_str.unwrap_or(single_level_str), muted));
            let used = core_w.saturating_add(best_meter_w);
            let spare = width.saturating_sub(used.saturating_add(1).saturating_add(*fr_w));
            append_recording_name(&mut left_spans, &badge.name, name_w, spare, muted);
            (fr_spans, *fr_w)
        } else if let (Some(ref dual_str), Some(dual_w)) = (&dual_level_str, dual_level_w) {
            if core_w
                .saturating_add(dual_w)
                .saturating_add(1)
                .saturating_add(right_full_w)
                <= width
            {
                left_spans.push((dual_str.clone(), muted));
                let used = core_w.saturating_add(dual_w);
                let spare =
                    width.saturating_sub(used.saturating_add(1).saturating_add(right_full_w));
                append_recording_name(&mut left_spans, &badge.name, name_w, spare, muted);
                (&right.full.0, right_full_w)
            } else if core_w
                .saturating_add(single_level_w)
                .saturating_add(1)
                .saturating_add(right_full_w)
                <= width
            {
                // Dropped name & mic level; keep single system level + full right.
                left_spans.push((single_level_str, muted));
                (&right.full.0, right_full_w)
            } else {
                select_recording_right_core_only(right, core_w, width)
            }
        } else if core_w
            .saturating_add(single_level_w)
            .saturating_add(1)
            .saturating_add(right_full_w)
            <= width
        {
            left_spans.push((single_level_str, muted));
            let used = core_w.saturating_add(single_level_w);
            let spare = width.saturating_sub(used.saturating_add(1).saturating_add(right_full_w));
            append_recording_name(&mut left_spans, &badge.name, name_w, spare, muted);
            (&right.full.0, right_full_w)
        } else {
            select_recording_right_core_only(right, core_w, width)
        };

    (left_spans, chosen_right, chosen_right_w)
}

fn select_recording_right_core_only(
    right: &StatusRightCandidates,
    core_w: usize,
    width: usize,
) -> (&HitStyledSpanLine, usize) {
    if core_w.saturating_add(1).saturating_add(right.full.1) <= width {
        (&right.full.0, right.full.1)
    } else if let Some((ref nc_spans, nc_w)) = right.no_cost {
        if core_w.saturating_add(1).saturating_add(nc_w) <= width {
            (nc_spans, nc_w)
        } else {
            (&right.mode_only.0, right.mode_only.1.min(width))
        }
    } else {
        (&right.mode_only.0, right.mode_only.1.min(width))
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
pub(crate) fn render_status_bar(
    area: Rect,
    bar: &StatusBarState<'_>,
    theme: Theme,
    hit_map: Option<&mut HitMap>,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let right = build_right_candidates(bar, theme);
    let Some(badge) = bar.recording else {
        // Not recording: left side is empty unless selection copy feedback is active;
        // shrink right: lang FIRST -> review count -> cost -> mic -> mode.
        let (right_spans, right_w) = select_idle_right(&right, width);
        let rx = area.x.saturating_add(width.saturating_sub(right_w) as u16);
        if bar.copied_notice {
            let copied_w = display_width(COPIED_LABEL);
            if copied_w.saturating_add(1).saturating_add(right_w) <= width {
                buf.set_stringn(area.x, area.y, COPIED_LABEL, copied_w, theme.muted());
            }
        }
        render_hit_span_line_clipped(rx, area.y, right_w, right_spans, hit_map, buf);
        return;
    };

    let (mut left_spans, chosen_right, chosen_right_w) =
        layout_recording_status(badge, &right, width, theme);
    let left_budget = width.saturating_sub(chosen_right_w.saturating_add(1));
    if bar.copied_notice && left_budget > 0 {
        let left_w: usize = left_spans.iter().map(|(s, _)| display_width(s)).sum();
        let suffix = format!(" · {COPIED_LABEL}");
        if left_w.saturating_add(display_width(&suffix)) <= left_budget {
            left_spans.push((suffix, theme.muted()));
        }
    }
    if left_budget > 0 {
        render_span_line_clipped(area.x, area.y, left_budget, &left_spans, buf);
    }
    let rx = area
        .x
        .saturating_add(width.saturating_sub(chosen_right_w) as u16);
    render_hit_span_line_clipped(rx, area.y, chosen_right_w, chosen_right, hit_map, buf);
}

#[cfg(test)]
mod pin_tests;
