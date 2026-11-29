//! Shared Notes pane and split Summary visual-line layout for screen rendering and drag selection
//! (`docs/tidy-plan.md` 1.2–1.3).

use rtt_core::{KeynoteKind, NotesView, ReviewState, SummaryState};
use time::UtcOffset;

use crate::key_config::RebindableAction;
use crate::markdown::{layout_markdown, MarkdownLineKind};
use crate::selection::annotate_wrapped_lines;
use crate::state::{
    format_note_hm, format_review_state, NOTES_EMPTY_DISABLED_TEXT, NOTES_EMPTY_ENABLED_TEXT,
    NOTES_WRITING_SUMMARY_TEXT,
};
use crate::wrap::{display_width, wrap_text};

/// One visual line of the Notes list or the split Summary body (`tidy-plan` NP-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotesLine {
    pub(crate) role: NotesLineRole,
    /// Same text as the selectable line: no hanging indent, label only for `SummaryDivider`.
    pub(crate) text: String,
    /// Hanging indent in cells (wrapped key point / bullet continuation lines only).
    pub(crate) x_offset: usize,
    /// Same meaning as `SelectableLine::continued` / `join_with_space`.
    pub(crate) continued: bool,
    pub(crate) join_with_space: bool,
    /// Owning key point index (`Some` only on key point lines).
    pub(crate) item: Option<usize>,
}

/// Visual role of a [`NotesLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotesLineRole {
    Blank,
    EmptyCopy,
    /// `text` = prefix + first chunk; `prefix_len` is the prefix length in bytes.
    /// `has_body` is `true` when wrapping the keynote body produced at least one chunk
    /// (preserving the screen's trailing body span even when the first chunk is `""`).
    KeynoteFirst {
        kind: KeynoteKind,
        prefix_len: usize,
        has_body: bool,
    },
    KeynoteCont,
    WritingSummary,
    /// `Summary · HH:MM`; the screen adds the trailing rule.
    SummaryDivider,
    /// Heading or Body only; Markdown blank lines become `Blank`.
    Markdown(MarkdownLineKind),
    SummaryFailed,
    Review {
        is_error: bool,
    },
}

/// Inputs for laying out the Notes key-points list (`tidy-plan` C-A1).
pub(crate) struct NotesLayoutCtx<'a> {
    pub(crate) notes: &'a NotesView,
    pub(crate) notes_enabled: bool,
    pub(crate) summary_key: &'a str,
    pub(crate) local_offset: UtcOffset,
    pub(crate) width: usize,
}

/// Returns the plain-text prefix rendered before a keynote/memo body (`annot-plan` A-5).
/// Moved from `screens/live/notes.rs` (`tidy-plan` NP-4).
#[must_use]
pub(crate) fn keynote_prefix_text(hm: &str, kind: KeynoteKind) -> String {
    match kind {
        KeynoteKind::Auto => format!("{hm}  "),
        KeynoteKind::Pinned => format!("{hm} ★ "),
        KeynoteKind::Memo => format!("{hm} Memo "),
    }
}

fn notes_empty_copy(notes_enabled: bool, summary_key: &str) -> String {
    if notes_enabled {
        NOTES_EMPTY_ENABLED_TEXT.to_string()
    } else if summary_key == RebindableAction::Summary.default_key() {
        NOTES_EMPTY_DISABLED_TEXT.to_string()
    } else {
        format!("Live notes are off. Press {summary_key} for a summary.")
    }
}

fn blank_line() -> NotesLine {
    NotesLine {
        role: NotesLineRole::Blank,
        text: String::new(),
        x_offset: 0,
        continued: false,
        join_with_space: false,
        item: None,
    }
}

fn single_line(role: NotesLineRole, text: String) -> NotesLine {
    NotesLine {
        role,
        text,
        x_offset: 0,
        continued: false,
        join_with_space: false,
        item: None,
    }
}

fn push_wrapped(out: &mut Vec<NotesLine>, original: &str, width: usize, role: NotesLineRole) {
    let wrapped = wrap_text(original, width);
    let breaks = annotate_wrapped_lines(original, &wrapped);
    for (text, (continued, join_with_space)) in wrapped.into_iter().zip(breaks) {
        out.push(NotesLine {
            role,
            text,
            x_offset: 0,
            continued,
            join_with_space,
            item: None,
        });
    }
}

fn push_markdown(out: &mut Vec<NotesLine>, markdown: &str, width: usize) {
    for line in layout_markdown(markdown, width) {
        match line.kind {
            MarkdownLineKind::Blank => out.push(blank_line()),
            kind @ (MarkdownLineKind::Heading | MarkdownLineKind::Body) => out.push(NotesLine {
                role: NotesLineRole::Markdown(kind),
                text: line.text,
                x_offset: line.x_offset,
                continued: line.continued,
                join_with_space: line.join_with_space,
                item: None,
            }),
        }
    }
}

/// Key points, or the empty-pane copy (`tidy-plan` section 1.1).
#[must_use]
pub(crate) fn layout_keynotes(ctx: &NotesLayoutCtx<'_>) -> Vec<NotesLine> {
    let notes = ctx.notes;
    let width = ctx.width;
    let mut out: Vec<NotesLine> = Vec::new();

    if notes.id.is_none()
        && notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
    {
        let empty_copy = notes_empty_copy(ctx.notes_enabled, ctx.summary_key);
        push_wrapped(&mut out, &empty_copy, width, NotesLineRole::EmptyCopy);
        return out;
    }

    for (item_idx, kn) in notes.keynotes.iter().enumerate() {
        let hm = format_note_hm(kn.at, ctx.local_offset);
        let prefix = keynote_prefix_text(&hm, kn.kind);
        let prefix_len = prefix.len();
        let prefix_w = display_width(&prefix);
        let indent_w = if width > prefix_w + 4 { prefix_w } else { 0 };
        let text_w = width.saturating_sub(indent_w).max(1);
        let wrapped = wrap_text(&kn.text, text_w);
        if wrapped.is_empty() {
            out.push(NotesLine {
                role: NotesLineRole::KeynoteFirst {
                    kind: kn.kind,
                    prefix_len,
                    has_body: false,
                },
                text: prefix,
                x_offset: 0,
                continued: false,
                join_with_space: false,
                item: Some(item_idx),
            });
        } else {
            let breaks = annotate_wrapped_lines(&kn.text, &wrapped);
            for (idx, (chunk, (continued, join_with_space))) in
                wrapped.into_iter().zip(breaks).enumerate()
            {
                if idx == 0 {
                    out.push(NotesLine {
                        role: NotesLineRole::KeynoteFirst {
                            kind: kn.kind,
                            prefix_len,
                            has_body: true,
                        },
                        text: format!("{prefix}{chunk}"),
                        x_offset: 0,
                        continued: false,
                        join_with_space: false,
                        item: Some(item_idx),
                    });
                } else {
                    out.push(NotesLine {
                        role: NotesLineRole::KeynoteCont,
                        text: chunk,
                        x_offset: indent_w,
                        continued,
                        join_with_space,
                        item: Some(item_idx),
                    });
                }
            }
        }
    }

    if notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
        && matches!(notes.review, ReviewState::Idle)
    {
        let empty_copy = notes_empty_copy(ctx.notes_enabled, ctx.summary_key);
        push_wrapped(&mut out, &empty_copy, width, NotesLineRole::EmptyCopy);
    }

    out
}

/// Summary section and review line for the single Notes pane. `after_content` is true when
/// lines already precede it, which adds the leading blank line.
#[must_use]
pub(crate) fn layout_summary_section(
    notes: &NotesView,
    local_offset: UtcOffset,
    width: usize,
    after_content: bool,
) -> Vec<NotesLine> {
    let mut out: Vec<NotesLine> = Vec::new();

    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if after_content {
                out.push(blank_line());
            }
            out.push(single_line(
                NotesLineRole::WritingSummary,
                NOTES_WRITING_SUMMARY_TEXT.to_string(),
            ));
            if !text.trim().is_empty() {
                out.push(blank_line());
                push_markdown(&mut out, text, width);
            }
        }
        SummaryState::Done { at, markdown } => {
            if after_content {
                out.push(blank_line());
            }
            let hm = format_note_hm(*at, local_offset);
            out.push(single_line(
                NotesLineRole::SummaryDivider,
                format!("Summary · {hm}"),
            ));
            if !markdown.trim().is_empty() {
                out.push(blank_line());
                push_markdown(&mut out, markdown, width);
            }
        }
        SummaryState::Failed { message } => {
            if after_content {
                out.push(blank_line());
            }
            push_wrapped(&mut out, message, width, NotesLineRole::SummaryFailed);
        }
    }

    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        if after_content || !out.is_empty() {
            out.push(blank_line());
        }
        push_wrapped(
            &mut out,
            &review_text,
            width,
            NotesLineRole::Review { is_error },
        );
    }

    out
}

/// Split Summary sub-pane body (no divider line).
#[must_use]
pub(crate) fn layout_summary_body(notes: &NotesView, width: usize) -> Vec<NotesLine> {
    let mut out: Vec<NotesLine> = Vec::new();

    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if !text.trim().is_empty() {
                push_markdown(&mut out, text, width);
            }
        }
        SummaryState::Done { markdown, .. } => {
            if !markdown.trim().is_empty() {
                push_markdown(&mut out, markdown, width);
            }
        }
        SummaryState::Failed { message } => {
            push_wrapped(&mut out, message, width, NotesLineRole::SummaryFailed);
        }
    }

    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        if !out.is_empty() {
            out.push(blank_line());
        }
        push_wrapped(
            &mut out,
            &review_text,
            width,
            NotesLineRole::Review { is_error },
        );
    }

    out
}
