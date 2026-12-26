//! Live reply dock rendering helper.

use crate::chrome::StyledSpanLine;
use crate::state::COPIED_LABEL;
use crate::theme::Theme;
use crate::wrap::{display_width, wrap_text};

pub(crate) fn build_reply_lines(
    replies: &[(String, Option<String>)],
    backend: &rtt_core::ReplyBackend,
    generating: bool,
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
    let mut divider = String::new();
    if backend.is_cli() {
        let thinking = if generating { " · Thinking…" } else { "" };
        divider = format!("─ {}{thinking} ", backend.short_label(""));
    }
    divider.push_str(&"─".repeat(width.saturating_sub(display_width(&divider))));
    out.push((vec![(divider, rule)], None));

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
