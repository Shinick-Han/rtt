//! Outer bottom status bar rendering.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_session_core::{CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode};

use crate::chrome::{render_hit_span_line_clipped, HitStyledSpanLine, StyledSpanLine};
use crate::hit::{HitMap, HitTarget};
use crate::state::{format_elapsed_hms, format_level_meter, DisplayMode, RecordingBadge};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width};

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
pub(crate) fn render_status_bar(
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
