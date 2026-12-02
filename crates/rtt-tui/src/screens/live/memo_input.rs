//! Live inline memo input editor and pin-text helpers (`docs/annot-plan.md` A-1, A-2, D-3).

use ratatui::buffer::Buffer;
use rtt_core::{NoteId, Timestamp, UiCommand};
use time::UtcOffset;

use crate::screens::live::say::layout_input_window;
use crate::state::format_note_hm;
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width};

/// Maximum number of Unicode scalar values (`char`s) accepted in the Live memo input line (A-1).
pub const MAX_MEMO_INPUT_CHARS: usize = 500;

/// Maximum number of Unicode scalar values (`char`s) kept when pinning selected lines (A-2).
pub const MAX_PIN_KEYNOTE_CHARS: usize = 300;

/// Notice shown when `pin` (`k`) is pressed without a Live translation selection (A-2).
pub const PIN_EMPTY_NOTICE: &str = "Select lines to pin first.";

/// Inline confirmation copy rendered on a selected notes item after pressing `Del` (D-2).
pub const NOTE_DELETE_CONFIRM_TEXT: &str = "Delete? Enter / Esc";

/// Whether the inline memo line is adding a new memo or editing an existing note item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemoInputMode {
    Add,
    Edit { note: NoteId, old_text: String },
}

/// Active state of the inline `Memo · HH:MM  _` editor drawn in the Say input slot (A-1, D-3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoInputState {
    pub(crate) at: Timestamp,
    pub(crate) mode: MemoInputMode,
    pub(crate) input: String,
    pub(crate) cursor_byte: usize,
    pub(crate) scroll_x: usize,
}

impl MemoInputState {
    /// Opens an empty memo input anchored at `at`.
    #[must_use]
    pub(crate) fn new_add(at: Timestamp) -> Self {
        Self {
            at,
            mode: MemoInputMode::Add,
            input: String::new(),
            cursor_byte: 0,
            scroll_x: 0,
        }
    }

    /// Opens the memo input pre-filled with `old_text` to edit an existing memo or pinned item.
    #[must_use]
    pub(crate) fn new_edit(note: NoteId, at: Timestamp, old_text: String) -> Self {
        let cursor_byte = old_text.len();
        Self {
            at,
            mode: MemoInputMode::Edit {
                note,
                old_text: old_text.clone(),
            },
            input: old_text,
            cursor_byte,
            scroll_x: 0,
        }
    }

    /// Returns `true` when editing an existing memo or pinned key point (`e`).
    #[must_use]
    pub(crate) fn is_edit(&self) -> bool {
        matches!(self.mode, MemoInputMode::Edit { .. })
    }

    /// Inserts a non-control character at the cursor if the buffer is below [`MAX_MEMO_INPUT_CHARS`].
    pub(crate) fn insert_char(&mut self, ch: char) -> bool {
        if ch.is_control() || self.input.chars().count() >= MAX_MEMO_INPUT_CHARS {
            return false;
        }
        let cursor = self.cursor_byte.min(self.input.len());
        self.input.insert(cursor, ch);
        self.cursor_byte = cursor.saturating_add(ch.len_utf8());
        true
    }

    /// Pastes text at the cursor using the same sanitization and 500-char cap as Say (`A-1`).
    pub(crate) fn paste(&mut self, text: &str) -> bool {
        let existing_chars = self.input.chars().count();
        let remaining = MAX_MEMO_INPUT_CHARS.saturating_sub(existing_chars);
        if remaining == 0 {
            return false;
        }

        let mut sanitized = String::with_capacity(text.len().min(remaining * 4));
        let mut added = 0usize;
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if added >= remaining {
                break;
            }
            match ch {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    sanitized.push(' ');
                    added += 1;
                }
                '\n' => {
                    sanitized.push(' ');
                    added += 1;
                }
                c if c.is_control() => {}
                c => {
                    sanitized.push(c);
                    added += 1;
                }
            }
        }

        if sanitized.is_empty() {
            return false;
        }
        let cursor = self.cursor_byte.min(self.input.len());
        self.input.insert_str(cursor, &sanitized);
        self.cursor_byte = cursor.saturating_add(sanitized.len());
        true
    }

    pub(crate) fn move_left(&mut self) -> bool {
        if self.cursor_byte == 0 {
            return false;
        }
        if let Some((prev_idx, _)) = self.input[..self.cursor_byte].char_indices().next_back() {
            self.cursor_byte = prev_idx;
            true
        } else {
            false
        }
    }

    pub(crate) fn move_right(&mut self) -> bool {
        if self.cursor_byte >= self.input.len() {
            return false;
        }
        if let Some(ch) = self.input[self.cursor_byte..].chars().next() {
            self.cursor_byte = self.cursor_byte.saturating_add(ch.len_utf8());
            true
        } else {
            false
        }
    }

    pub(crate) fn move_home(&mut self) -> bool {
        if self.cursor_byte == 0 {
            return false;
        }
        self.cursor_byte = 0;
        self.scroll_x = 0;
        true
    }

    pub(crate) fn move_end(&mut self) -> bool {
        if self.cursor_byte == self.input.len() {
            return false;
        }
        self.cursor_byte = self.input.len();
        true
    }

    pub(crate) fn backspace(&mut self) -> bool {
        if self.cursor_byte == 0 {
            return false;
        }
        if let Some((prev_idx, _)) = self.input[..self.cursor_byte].char_indices().next_back() {
            self.input.remove(prev_idx);
            self.cursor_byte = prev_idx;
            true
        } else {
            false
        }
    }

    pub(crate) fn delete(&mut self) -> bool {
        if self.cursor_byte >= self.input.len() {
            return false;
        }
        self.input.remove(self.cursor_byte);
        true
    }

    pub(crate) fn clear_line(&mut self) -> bool {
        if self.input.is_empty() && self.cursor_byte == 0 && self.scroll_x == 0 {
            return false;
        }
        self.input.clear();
        self.cursor_byte = 0;
        self.scroll_x = 0;
        true
    }

    /// Formats the leading `Memo · HH:MM  ` prompt for the anchored timestamp.
    #[must_use]
    pub(crate) fn prompt(&self, local_offset: UtcOffset) -> String {
        let hm = format_note_hm(self.at, local_offset);
        format!("Memo · {hm}  ")
    }

    /// Validates and constructs the submit result:
    /// - `None` when the trimmed text is empty (do not submit or close).
    /// - `Some(None)` when editing produced no text change (close without emitting a command).
    /// - `Some(Some(cmd))` when a `UiCommand::AddMemo` or `UiCommand::EditNoteItem` should fire.
    #[must_use]
    pub(crate) fn build_submit_command(&self) -> Option<Option<UiCommand>> {
        let trimmed = self.input.trim();
        if trimmed.is_empty() {
            return None;
        }
        let text: String = trimmed.chars().take(MAX_MEMO_INPUT_CHARS).collect();
        match &self.mode {
            MemoInputMode::Add => Some(Some(UiCommand::AddMemo { at: self.at, text })),
            MemoInputMode::Edit { note, old_text } => {
                if text == *old_text {
                    Some(None)
                } else {
                    Some(Some(UiCommand::EditNoteItem {
                        note: note.clone(),
                        at: self.at,
                        old_text: old_text.clone(),
                        new_text: text,
                    }))
                }
            }
        }
    }
}

/// Collapses internal whitespace runs to single spaces and truncates to [`MAX_PIN_KEYNOTE_CHARS`].
#[must_use]
pub fn normalize_pin_text(raw: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for word in raw.split_whitespace() {
        if count >= MAX_PIN_KEYNOTE_CHARS {
            break;
        }
        if !out.is_empty() {
            if count + 1 >= MAX_PIN_KEYNOTE_CHARS {
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= MAX_PIN_KEYNOTE_CHARS {
                break;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

/// Renders the inline `Memo · HH:MM  <input>` row into `buf` and returns the terminal cursor
/// position `(x, y)` inside that row.
pub(crate) fn render_memo_input_row(
    x: u16,
    y: u16,
    width: usize,
    memo: &mut MemoInputState,
    local_offset: UtcOffset,
    theme: Theme,
    buf: &mut Buffer,
) -> Option<(u16, u16)> {
    let prompt = memo.prompt(local_offset);
    render_prompted_input_row(x, y, width, &prompt, memo, theme, buf)
}

/// Renders `prompt` followed by the editable text of `memo` and returns the terminal cursor
/// position `(x, y)` inside that row (shared by the memo line and the speaker name popup).
pub(crate) fn render_prompted_input_row(
    x: u16,
    y: u16,
    width: usize,
    prompt: &str,
    memo: &mut MemoInputState,
    theme: Theme,
    buf: &mut Buffer,
) -> Option<(u16, u16)> {
    if width == 0 {
        return None;
    }

    let prompt_clipped = truncate_to_width(prompt, width);
    let prompt_w = display_width(&prompt_clipped);
    if prompt_w > 0 {
        buf.set_stringn(x, y, &prompt_clipped, prompt_w, theme.primary_bold());
    }

    let avail_w = width.saturating_sub(prompt_w);
    if avail_w == 0 {
        return Some((x.saturating_add(width.saturating_sub(1) as u16), y));
    }

    let (visible, cursor_offset) =
        layout_input_window(&memo.input, memo.cursor_byte, avail_w, &mut memo.scroll_x);
    if !visible.is_empty() {
        buf.set_stringn(
            x.saturating_add(prompt_w as u16),
            y,
            &visible,
            avail_w,
            theme.primary(),
        );
    }

    let cursor_x = x
        .saturating_add(prompt_w as u16)
        .saturating_add(cursor_offset as u16)
        .min(x.saturating_add(width.saturating_sub(1) as u16));
    Some((cursor_x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_pin_text_collapses_whitespace_and_caps_at_300_chars() {
        assert_eq!(normalize_pin_text("   "), "");
        assert_eq!(
            normalize_pin_text("  Hello\r\n\tworld   from\nRTT  "),
            "Hello world from RTT"
        );
        let long = format!("{} {}", "a".repeat(298), "bcdef");
        let capped = normalize_pin_text(&long);
        assert_eq!(capped.chars().count(), MAX_PIN_KEYNOTE_CHARS);
        assert_eq!(capped, format!("{} b", "a".repeat(298)));

        let boundary = format!("{} xyz", "가".repeat(299));
        let capped_boundary = normalize_pin_text(&boundary);
        assert_eq!(capped_boundary, "가".repeat(299));
    }

    #[test]
    fn memo_input_enforces_500_char_cap_and_sanitizes_paste() {
        let mut memo = MemoInputState::new_add(Timestamp::from_millis(0));
        assert!(memo.paste("first\r\nsecond\nthird\r\x07ok"));
        assert_eq!(memo.input, "first second third ok");

        let filler = "한".repeat(MAX_MEMO_INPUT_CHARS);
        memo.clear_line();
        assert!(memo.paste(&filler));
        assert_eq!(memo.input.chars().count(), MAX_MEMO_INPUT_CHARS);
        assert!(!memo.insert_char('x'));
        assert!(!memo.paste("more"));
    }
}
