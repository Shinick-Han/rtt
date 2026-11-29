//! Shared Markdown summary layout and styled screen rendering (`docs/mdrender-plan.md`).

use crate::chrome::StyledSpanLine;
use crate::selection::annotate_wrapped_lines;
use crate::theme::Theme;
use crate::wrap::{display_width, wrap_text};

/// One visual line of a wrapped Markdown summary (`mdrender-plan` MD-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkdownLine {
    pub(crate) kind: MarkdownLineKind,
    /// Visible text without the hanging indent (empty for `Blank`).
    pub(crate) text: String,
    /// Hanging indent in cells (non-zero only on wrapped bullet continuation lines).
    pub(crate) x_offset: usize,
    /// Same meaning as `SelectableLine::continued` / `join_with_space`.
    pub(crate) continued: bool,
    pub(crate) join_with_space: bool,
}

/// Visual role of a [`MarkdownLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkdownLineKind {
    Heading,
    Body,
    Blank,
}

/// Wraps `markdown` to `width` cells using the summary rules (`mdrender-plan` section 1).
#[must_use]
pub(crate) fn layout_markdown(markdown: &str, width: usize) -> Vec<MarkdownLine> {
    let mut out: Vec<MarkdownLine> = Vec::new();

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_end().trim_start();
        if trimmed.is_empty() {
            if !out.is_empty()
                && !out
                    .last()
                    .is_some_and(|l| l.kind == MarkdownLineKind::Blank)
            {
                out.push(MarkdownLine {
                    kind: MarkdownLineKind::Blank,
                    text: String::new(),
                    x_offset: 0,
                    continued: false,
                    join_with_space: false,
                });
            }
            continue;
        }

        // Markdown heading: 1..=6 leading `#` followed by space/tab (or end of line).
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                let heading_text = rest.trim();
                if !heading_text.is_empty() {
                    let wrapped = wrap_text(heading_text, width);
                    let breaks = annotate_wrapped_lines(heading_text, &wrapped);
                    for (text, (continued, join_with_space)) in wrapped.into_iter().zip(breaks) {
                        out.push(MarkdownLine {
                            kind: MarkdownLineKind::Heading,
                            text,
                            x_offset: 0,
                            continued,
                            join_with_space,
                        });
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
                out.push(MarkdownLine {
                    kind: MarkdownLineKind::Body,
                    text: marker.to_string(),
                    x_offset: 0,
                    continued: false,
                    join_with_space: false,
                });
            } else {
                let breaks = annotate_wrapped_lines(item_text, &wrapped);
                for (idx, (chunk, (continued, join_with_space))) in
                    wrapped.into_iter().zip(breaks).enumerate()
                {
                    if idx == 0 {
                        out.push(MarkdownLine {
                            kind: MarkdownLineKind::Body,
                            text: format!("{marker}{chunk}"),
                            x_offset: 0,
                            continued: false,
                            join_with_space: false,
                        });
                    } else {
                        out.push(MarkdownLine {
                            kind: MarkdownLineKind::Body,
                            text: chunk,
                            x_offset: indent_w,
                            continued,
                            join_with_space,
                        });
                    }
                }
            }
        } else {
            let wrapped = wrap_text(trimmed, width);
            let breaks = annotate_wrapped_lines(trimmed, &wrapped);
            for (text, (continued, join_with_space)) in wrapped.into_iter().zip(breaks) {
                out.push(MarkdownLine {
                    kind: MarkdownLineKind::Body,
                    text,
                    x_offset: 0,
                    continued,
                    join_with_space,
                });
            }
        }
    }

    while out
        .last()
        .is_some_and(|l| l.kind == MarkdownLineKind::Blank)
    {
        out.pop();
    }
    out
}

/// Screen lines: `Heading` -> `theme.primary_bold()`, `Body` -> `theme.body()`, `Blank` -> empty line.
/// Text is `" ".repeat(x_offset) + text` as one span.
#[must_use]
pub(crate) fn markdown_styled_lines(
    markdown: &str,
    width: usize,
    theme: Theme,
) -> Vec<StyledSpanLine> {
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    layout_markdown(markdown, width)
        .into_iter()
        .map(|line| match line.kind {
            MarkdownLineKind::Blank => Vec::new(),
            MarkdownLineKind::Heading => {
                let text = if line.x_offset > 0 {
                    format!("{}{}", " ".repeat(line.x_offset), line.text)
                } else {
                    line.text
                };
                vec![(text, primary_bold)]
            }
            MarkdownLineKind::Body => {
                let text = if line.x_offset > 0 {
                    format!("{}{}", " ".repeat(line.x_offset), line.text)
                } else {
                    line.text
                };
                vec![(text, body)]
            }
        })
        .collect()
}
