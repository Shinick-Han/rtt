//! F10 language panel rendering helper.

use ratatui::crossterm::event::KeyCode;
use rtt_core::CaptionLocale;

use crate::chrome::hints::{
    border_hint_segments_to_spans, border_hint_segments_width, HintSegment,
};
use crate::chrome::StyledSpanLine;
use crate::hit::HitTarget;
use crate::state::{LangPanelRow, LangPanelState};
use crate::theme::Theme;
use crate::wrap::wrap_text;

pub(crate) fn build_lang_panel_lines(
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
