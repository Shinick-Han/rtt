//! F10 language panel rendering helper.

use rtt_core::CaptionLocale;

use crate::chrome::hints::{
    border_hint_segments_to_spans, select_hint_candidate_or_shortest, HintSegment,
};
use crate::chrome::StyledSpanLine;
use crate::keymap::KeyContext;
use crate::state::{LangPanelRow, LangPanelState};
use crate::theme::Theme;
use crate::wrap::wrap_text;

pub(crate) fn build_lang_panel_lines(
    panel: &LangPanelState,
    installed: &[CaptionLocale],
    width: usize,
    theme: Theme,
) -> (Vec<StyledSpanLine>, Vec<HintSegment>) {
    if width == 0 {
        return (Vec::new(), Vec::new());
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

    let chosen = select_hint_candidate_or_shortest(KeyContext::LangPanel, width, width);
    out.push(border_hint_segments_to_spans(&chosen, theme));

    (out, chosen)
}
