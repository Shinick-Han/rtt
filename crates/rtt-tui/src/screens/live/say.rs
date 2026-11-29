//! Say pane state, single-line Unicode/Hangul input editor, list rendering, and copy helpers
//! (`docs/say-plan.md` sections 3.2 & 3.4).

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use rtt_core::{ComposeId, ComposeState, Lang};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use unicode_width::UnicodeWidthChar;

use crate::chrome::{render_scrollbar, StyledSpanLine};
use crate::hit::{HitTarget, ScrollTarget};
use crate::key_config::RebindableAction;
use crate::screens::live::memo_input::render_memo_input_row;
use crate::selection::{
    apply_selection_highlight, build_say_selectable_lines, PaneViewport, SelectableLines,
    SelectablePane,
};
use crate::state::{LiveFocus, TuiState, COPIED_LABEL, COPY_FEEDBACK_DURATION};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width, wrap_text};

/// Maximum number of Say translation entries kept in memory (oldest evicted first, C-3).
pub const MAX_SAY_ENTRIES: usize = 30;

/// Maximum number of Unicode scalar values (`char`s) sent per Say compose request (C-3).
pub const MAX_SAY_INPUT_CHARS: usize = 500;

/// Status text rendered below a Say entry while translation is in flight (C-3).
pub const SAY_TRANSLATING_TEXT: &str = "Translating…";

/// Input prompt prefix rendered at the start of the Say input line (`› `, width 2).
const SAY_PROMPT: &str = "› ";
const SAY_PROMPT_W: usize = 2;

/// One Say translation item shown in the Say list above the input line (C-3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SayEntry {
    /// TUI-assigned identifier (starts at `ComposeId(1)`).
    pub id: ComposeId,
    /// User-authored text sent for translation (trimmed and truncated to [`MAX_SAY_INPUT_CHARS`]).
    pub source: String,
    /// Latest compose translation state pushed via `UiUpdate::Compose`.
    pub state: ComposeState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SayLinesCacheKey {
    version: u64,
    width: usize,
    theme: Theme,
    copied_id: Option<ComposeId>,
}

#[derive(Debug, Default)]
struct SayLinesCache {
    key: Option<SayLinesCacheKey>,
    lines: Vec<(StyledSpanLine, Option<usize>)>,
    selectable: SelectableLines,
}

/// Pure UI state for the Live Say pane: text input buffer, cursor, horizontal scroll,
/// entry list (capped at [`MAX_SAY_ENTRIES`]), vertical scroll, and copy feedback.
#[derive(Debug)]
pub(crate) struct SayState {
    pub(crate) input: String,
    /// Byte offset of the editing cursor inside `input` (always on a UTF-8 char boundary).
    pub(crate) cursor_byte: usize,
    /// Horizontal display-column offset keeping the cursor visible on narrow widths.
    pub(crate) scroll_x: usize,
    pub(crate) next_id: u64,
    pub(crate) entries: Vec<SayEntry>,
    pub(crate) entries_version: u64,
    pub(crate) follow: bool,
    pub(crate) scroll_top: usize,
    pub(crate) viewport_height: usize,
    pub(crate) total_lines: usize,
    pub(crate) copied_id: Option<ComposeId>,
    pub(crate) copied_until: Option<Instant>,
    pub(crate) cursor_pos: Option<(u16, u16)>,
    cache: SayLinesCache,
}

impl Default for SayState {
    fn default() -> Self {
        Self::new()
    }
}

impl SayState {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            input: String::new(),
            cursor_byte: 0,
            scroll_x: 0,
            next_id: 1,
            entries: Vec::new(),
            entries_version: 0,
            follow: true,
            scroll_top: 0,
            viewport_height: 0,
            total_lines: 0,
            copied_id: None,
            copied_until: None,
            cursor_pos: None,
            cache: SayLinesCache::default(),
        }
    }

    pub(crate) fn insert_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        self.input.insert(self.cursor_byte, ch);
        self.cursor_byte = self.cursor_byte.saturating_add(ch.len_utf8());
        true
    }

    /// Pastes text into the Say input buffer at the cursor position (`keep-plan` 3.5).
    ///
    /// Replaces newlines (`\r\n`, `\n`, `\r`) with spaces, drops other control characters,
    /// and caps the resulting buffer length at [`MAX_SAY_INPUT_CHARS`] (500 characters).
    pub(crate) fn paste(&mut self, text: &str) -> bool {
        let existing_chars = self.input.chars().count();
        let remaining = MAX_SAY_INPUT_CHARS.saturating_sub(existing_chars);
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

    /// Trims and submits the current input line, returning `(id, text)` for `UiCommand::Compose`.
    /// Returns `None` when the trimmed input is empty.
    pub(crate) fn submit(&mut self) -> Option<(ComposeId, String)> {
        let trimmed = self.input.trim();
        if trimmed.is_empty() {
            return None;
        }
        let text: String = trimmed.chars().take(MAX_SAY_INPUT_CHARS).collect();
        self.input.clear();
        self.cursor_byte = 0;
        self.scroll_x = 0;

        let id = ComposeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.entries.push(SayEntry {
            id,
            source: text.clone(),
            state: ComposeState::Translating,
        });
        if self.entries.len() > MAX_SAY_ENTRIES {
            let excess = self.entries.len() - MAX_SAY_ENTRIES;
            self.entries.drain(0..excess);
            if let Some(copied) = self.copied_id {
                if !self.entries.iter().any(|e| e.id == copied) {
                    self.copied_id = None;
                    self.copied_until = None;
                }
            }
        }
        self.entries_version = self.entries_version.wrapping_add(1);
        self.follow = true;
        Some((id, text))
    }

    /// Applies an incoming `UiUpdate::Compose { id, state }` to the matching entry, if still present.
    pub(crate) fn apply_compose(&mut self, id: ComposeId, state: ComposeState) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            if entry.state != state {
                entry.state = state;
                self.entries_version = self.entries_version.wrapping_add(1);
                return true;
            }
        }
        false
    }

    /// Copies the translated sentence for entry index `idx` if it is `ComposeState::Done`.
    pub(crate) fn copy_entry(&mut self, idx: usize, now: Instant) -> Option<String> {
        let entry = self.entries.get(idx)?;
        let ComposeState::Done { ref text, .. } = entry.state else {
            return None;
        };
        let copied_text = text.clone();
        self.copied_id = Some(entry.id);
        self.copied_until = Some(now + COPY_FEEDBACK_DURATION);
        Some(copied_text)
    }

    pub(crate) fn expire_copied(&mut self, now: Instant) -> bool {
        if let Some(deadline) = self.copied_until {
            if now >= deadline {
                self.copied_id = None;
                self.copied_until = None;
                return true;
            }
        }
        false
    }

    pub(crate) fn sync_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.total_lines = total_lines;
        self.viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if self.follow || self.scroll_top > max_scroll {
            self.scroll_top = max_scroll;
        }
        self.scroll_top
    }

    pub(crate) fn scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self.total_lines.saturating_sub(self.viewport_height);
        let prev_top = if self.follow {
            max_scroll
        } else {
            self.scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.follow;
        self.scroll_top = next_top;
        if next_top < max_scroll {
            self.follow = false;
        }
        next_top != prev_top || self.follow != was_follow
    }

    pub(crate) fn scroll_down(&mut self, delta: usize) -> bool {
        if self.follow {
            return false;
        }
        let max_scroll = self.total_lines.saturating_sub(self.viewport_height);
        let prev_top = self.scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.scroll_top = next_top;
        if next_top >= max_scroll {
            self.follow = true;
        }
        next_top != prev_top || self.follow
    }

    pub(crate) fn selectable_lines(&self) -> &SelectableLines {
        &self.cache.selectable
    }

    fn ensure_lines_cached(&mut self, width: usize, theme: Theme) {
        let key = SayLinesCacheKey {
            version: self.entries_version,
            width,
            theme,
            copied_id: self.copied_id,
        };
        if self.cache.key.as_ref() == Some(&key) {
            return;
        }
        self.cache.lines = build_say_entry_lines(&self.entries, self.copied_id, width, theme);
        self.cache.selectable = build_say_selectable_lines(&self.entries, self.copied_id, width);
        self.cache.key = Some(key);
    }
}

/// Resolves the Say pane `(source, target)` language pair per `docs/say-plan.md` section 3.2 (C-1).
///
/// - `source`: the user's language (`status.target`, default Korean).
/// - `target`: the heard/conversation language when set and different from `source`;
///   otherwise English (`Some(Lang::En)`) if `source != Lang::En`, or `None` when `source == Lang::En`
///   and heard language is unknown or English.
#[must_use]
pub fn resolve_say_languages(status: &LanguageStatus) -> (Lang, Option<Lang>) {
    let source = status.target;
    let heard = match status.caption {
        CaptionLocaleState::Set(loc) => Some(loc.lang()),
        CaptionLocaleState::Applying { .. }
        | CaptionLocaleState::NeedsRestart { .. }
        | CaptionLocaleState::Failed { .. }
        | CaptionLocaleState::Unknown => None,
    };
    let target = match heard {
        Some(h) if h != source => Some(h),
        _ if source != Lang::En => Some(Lang::En),
        _ => None,
    };
    (source, target)
}

/// Formats the Say divider label (`" Say · Korean → English "`) using [`resolve_say_languages`].
#[must_use]
pub(crate) fn say_border_label(status: &LanguageStatus) -> String {
    let (source, target) = resolve_say_languages(status);
    match target {
        Some(tgt) => format!(" Say · {} → {} ", source.label(), tgt.label()),
        None => format!(" Say · {} ", source.label()),
    }
}

/// Computes the horizontally scrolled visible slice of `input` and the cursor's cell offset
/// within `avail_w` (Unicode/Hangul 2-cell width aware, C-3).
///
/// Updates `scroll_x` in place so the cursor stays visible without splitting double-width chars.
pub(crate) fn layout_input_window(
    input: &str,
    cursor_byte: usize,
    avail_w: usize,
    scroll_x: &mut usize,
) -> (String, usize) {
    if avail_w == 0 {
        return (String::new(), 0);
    }
    let clamped_cursor = cursor_byte.min(input.len());
    let cursor_col = display_width(&input[..clamped_cursor]);
    let cursor_char_w = input[clamped_cursor..]
        .chars()
        .next()
        .and_then(UnicodeWidthChar::width)
        .unwrap_or(1)
        .max(1)
        .min(avail_w);
    let needed_end = cursor_col.saturating_add(cursor_char_w);

    if cursor_col < *scroll_x {
        *scroll_x = cursor_col;
    } else if needed_end > (*scroll_x).saturating_add(avail_w) {
        *scroll_x = needed_end.saturating_sub(avail_w);
    }

    // Snap `scroll_x` forward if it lands in the middle of a double-width character.
    let mut col = 0usize;
    let mut start_byte = input.len();
    let mut effective_scroll = *scroll_x;
    for (byte_idx, ch) in input.char_indices() {
        let cw = ch.width().unwrap_or(0);
        if col >= *scroll_x {
            start_byte = byte_idx;
            effective_scroll = col;
            break;
        }
        let next_col = col.saturating_add(cw);
        if next_col > *scroll_x {
            // `scroll_x` fell inside this wide character; skip past it to avoid half-cells.
            start_byte = byte_idx.saturating_add(ch.len_utf8());
            effective_scroll = next_col;
            break;
        }
        col = next_col;
    }
    if cursor_col < effective_scroll {
        effective_scroll = cursor_col;
        start_byte = clamped_cursor;
    }
    *scroll_x = effective_scroll;

    let visible = truncate_to_width(&input[start_byte..], avail_w);
    let cursor_offset = cursor_col
        .saturating_sub(effective_scroll)
        .min(avail_w.saturating_sub(1));
    (visible, cursor_offset)
}

fn build_say_entry_lines(
    entries: &[SayEntry],
    copied_id: Option<ComposeId>,
    width: usize,
    theme: Theme,
) -> Vec<(StyledSpanLine, Option<usize>)> {
    if width == 0 || entries.is_empty() {
        return Vec::new();
    }

    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();
    let copied_suffix_w = 1usize.saturating_add(display_width(COPIED_LABEL));
    let mut out: Vec<(StyledSpanLine, Option<usize>)> = Vec::new();

    for (idx, entry) in entries.iter().enumerate() {
        let click_idx = matches!(entry.state, ComposeState::Done { .. }).then_some(idx);

        // Source text (user-authored) in muted style.
        for line in wrap_text(&entry.source, width) {
            out.push((vec![(line, muted)], click_idx));
        }

        // Translation / in-flight / failure below source.
        match &entry.state {
            ComposeState::Translating => {
                out.push((
                    vec![(truncate_to_width(SAY_TRANSLATING_TEXT, width), muted)],
                    None,
                ));
            }
            ComposeState::Done { text, .. } => {
                let is_copied = copied_id == Some(entry.id);
                let wrapped = wrap_text(text, width);
                let total = wrapped.len();
                let mut copied_placed = false;
                if total == 0 {
                    if is_copied {
                        out.push((vec![(COPIED_LABEL.to_string(), muted)], click_idx));
                    }
                } else {
                    for (line_idx, line) in wrapped.into_iter().enumerate() {
                        let is_last = line_idx + 1 == total;
                        let line_w = display_width(&line);
                        let mut spans = vec![(line, body)];
                        if is_copied && is_last && line_w.saturating_add(copied_suffix_w) <= width {
                            spans.push((format!(" {COPIED_LABEL}"), muted));
                            copied_placed = true;
                        }
                        out.push((spans, click_idx));
                    }
                    if is_copied && !copied_placed {
                        out.push((vec![(COPIED_LABEL.to_string(), muted)], click_idx));
                    }
                }
            }
            ComposeState::Failed { message } => {
                for line in wrap_text(message, width) {
                    out.push((vec![(line, danger)], None));
                }
            }
        }
    }

    out
}

/// Renders the Live Say pane body (scrollable entry list above a single-line input prompt)
/// inside `text`, with optional list scrollbar in `sb` (`docs/say-plan.md` 3.4).
///
/// Updates `state`'s Say scroll metrics, registers `HitTarget::SayEntry` targets for translated
/// items, and records the terminal cursor position when `LiveFocus::Say` is active.
pub(crate) fn render_say_content(text: Rect, sb: Rect, state: &mut TuiState, buf: &mut Buffer) {
    state.live.say.cursor_pos = None;
    if text.width == 0 || text.height == 0 {
        state.live.say.sync_scroll_metrics(0, 0);
        state.live.selection.say.viewport = PaneViewport::default();
        return;
    }

    let width = usize::from(text.width);
    let theme = state.theme();
    let focused = state.live_focus() == LiveFocus::Say
        && !state.is_lang_panel_open()
        && state.active_tab() == crate::state::ActiveTab::Live;

    let input_y = text.y.saturating_add(text.height.saturating_sub(1));
    let list_h = usize::from(text.height.saturating_sub(1));

    // 1. Scrollable Say entry list (oldest first, newest at bottom right above the input line).
    if list_h > 0 {
        state.live.say.ensure_lines_cached(width, theme);
        let total_lines = state.live.say.cache.lines.len();
        let scroll_top = state.live.say.sync_scroll_metrics(total_lines, list_h);
        let y_base = if total_lines < list_h {
            text.y
                .saturating_add(list_h.saturating_sub(total_lines) as u16)
        } else {
            text.y
        };
        let visible_lines = total_lines.saturating_sub(scroll_top).min(list_h);
        let say_viewport = PaneViewport {
            area: Rect::new(text.x, text.y, text.width, list_h as u16),
            y_base,
            scroll_top,
            visible_lines,
        };
        state.live.selection.say.viewport = say_viewport;
        for (offset, (spans, entry_idx)) in state
            .live
            .say
            .cache
            .lines
            .iter()
            .skip(scroll_top)
            .take(list_h)
            .enumerate()
        {
            let y = y_base.saturating_add(offset as u16);
            render_span_line_clipped(text.x, y, width, spans, buf);
            if let Some(idx) = *entry_idx {
                state.hit_map.push(
                    Rect::new(text.x, y, text.width, 1),
                    HitTarget::SayEntry(idx),
                );
            }
        }
        apply_selection_highlight(
            SelectablePane::Say,
            say_viewport,
            state.live.say.selectable_lines(),
            state.live.selection.selection,
            theme,
            buf,
        );
        if total_lines > list_h && sb.width > 0 {
            let sb_rect = Rect::new(sb.x, text.y, 1, list_h as u16);
            state.live.sb_say = Some(sb_rect);
            state
                .hit_map
                .push(sb_rect, HitTarget::Scrollbar(ScrollTarget::SayList));
            render_scrollbar(sb_rect, total_lines, list_h, scroll_top, theme, buf);
        } else {
            state.live.sb_say = None;
        }
    } else {
        state.live.sb_say = None;
        state.live.say.sync_scroll_metrics(0, 0);
        state.live.selection.say.viewport = PaneViewport::default();
    }

    // 2. Bottom input row: inline Memo input when open (A-1/D-3), otherwise Say input (`› `).
    if state.active_tab() == crate::state::ActiveTab::Live
        && !state.is_lang_panel_open()
        && !state.is_save_panel_open()
        && state.live.memo_input.is_some()
    {
        let local_offset = state.local_offset();
        if let Some(ref mut memo) = state.live.memo_input {
            state.live.memo_cursor_pos =
                render_memo_input_row(text.x, input_y, width, memo, local_offset, theme, buf);
        }
        return;
    }

    if state.live.say.input.is_empty() && !focused {
        let say_key = state.keymap().active_key_label(RebindableAction::Say);
        let (source, _) = resolve_say_languages(state.language_status());
        let hint = format!(
            "{say_key}  Type what you want to say in {}, Enter to translate",
            source.label()
        );
        let clipped = truncate_to_width(&hint, width);
        buf.set_stringn(text.x, input_y, &clipped, width, theme.muted());
        return;
    }

    let prompt_style = if focused {
        theme.primary_bold()
    } else {
        theme.muted()
    };
    let text_style = if focused {
        theme.primary()
    } else {
        theme.body()
    };

    let prompt_clipped = truncate_to_width(SAY_PROMPT, width);
    let prompt_w = display_width(&prompt_clipped);
    if prompt_w > 0 {
        buf.set_stringn(text.x, input_y, &prompt_clipped, prompt_w, prompt_style);
    }

    let avail_w = width.saturating_sub(SAY_PROMPT_W);
    let (visible, cursor_offset) = layout_input_window(
        &state.live.say.input,
        state.live.say.cursor_byte,
        avail_w,
        &mut state.live.say.scroll_x,
    );
    if avail_w > 0 && !visible.is_empty() {
        buf.set_stringn(
            text.x.saturating_add(SAY_PROMPT_W as u16),
            input_y,
            &visible,
            avail_w,
            text_style,
        );
    }

    if focused && width > 0 {
        let cursor_x = text
            .x
            .saturating_add(SAY_PROMPT_W as u16)
            .saturating_add(cursor_offset as u16)
            .min(text.x.saturating_add(text.width.saturating_sub(1)));
        state.live.say.cursor_pos = Some((cursor_x, input_y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn say_prompt_display_width_matches_constant() {
        assert_eq!(display_width(SAY_PROMPT), SAY_PROMPT_W);
    }

    #[test]
    fn layout_input_window_snaps_past_straddling_hangul_and_keeps_cursor_in_bounds() {
        let input = "가나다라";
        let mut scroll_x = 0usize;

        // Cursor at end (col 8) in 5-cell window -> scroll_x snaps to 4 ("다라", cursor at 4).
        let (vis, cur) = layout_input_window(input, input.len(), 5, &mut scroll_x);
        assert_eq!(vis, "다라");
        assert_eq!(cur, 4);
        assert_eq!(scroll_x, 4);

        // Narrow 4-cell window with cursor at end (col 8): raw scroll_x=5 straddles '다'[4..6),
        // so it snaps to 6 ("라", cursor at 2 < 4).
        let mut scroll4 = 0usize;
        let (vis4, cur4) = layout_input_window(input, input.len(), 4, &mut scroll4);
        assert_eq!(vis4, "라");
        assert_eq!(cur4, 2);
        assert_eq!(scroll4, 6);

        // Moving cursor left to start of '나' (byte 3, col 2) scrolls back to col 2 cleanly.
        let (vis_back, cur_back) = layout_input_window(input, "가".len(), 4, &mut scroll4);
        assert_eq!(vis_back, "나다");
        assert_eq!(cur_back, 0);
        assert_eq!(scroll4, 2);
    }

    #[test]
    fn say_line_cache_reuses_entries_until_version_width_theme_or_copied_changes() {
        let mut say = SayState::new();
        say.insert_char('a');
        let (id, _) = say.submit().expect("submit");
        say.apply_compose(
            id,
            ComposeState::Done {
                text: "Hello".to_string(),
                target: Lang::En,
            },
        );
        say.ensure_lines_cached(40, Theme::Dark);
        let ptr1 = say.cache.lines.as_ptr();
        say.ensure_lines_cached(40, Theme::Dark);
        assert_eq!(say.cache.lines.as_ptr(), ptr1, "must reuse cached lines");

        // Changing width invalidates cache and rebuilds.
        say.ensure_lines_cached(20, Theme::Dark);
        assert_eq!(say.cache.key.as_ref().map(|k| k.width), Some(20));
    }
}
