//! Live translation, notes pane, reply dock, and language panel screen.

pub(crate) mod keys;
pub(crate) mod lang_panel;
pub(crate) mod mouse;
pub(crate) mod notes;
pub(crate) mod render;
pub(crate) mod reply;
pub(crate) mod say;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::time::Instant;

use ratatui::layout::Rect;
use rtt_core::{
    ComposeId, EntryState, ExportState, NotesView, ReplyState, ReviewState, ReviewStatus,
    SentenceId, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use rtt_uicommon::format::{
    format_entry, format_reply_state, format_source_banner, FormattedReply, FormattedRow,
};
use rtt_uicommon::history::{HistoryIndex, UpsertAction};
use throbber_widgets_tui::ThrobberState;

use crate::layout::{LiveLayoutFlags, PaneSizes, Splitter};
use crate::screens::live::say::{SayEntry, SayState};
use crate::selection::{LiveSelectionState, SelectablePane};
use crate::state::{AlertLine, LangPanelState, LiveFocus, TuiState, SPINNER_TICK_INTERVAL};

/// In-progress splitter drag state inside the Live tab (`say-plan` 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveSplitterDrag {
    pub(crate) splitter: Splitter,
    pub(crate) moved: bool,
}

/// Live screen state (transcript rows, reply dock, scroll state, F10 language panel, notes pane).
#[derive(Debug)]
pub(crate) struct LiveScreen {
    pub(crate) lang_panel: Option<LangPanelState>,
    pub(crate) lang_panel_value_x: u16,
    pub(crate) history_index: HistoryIndex,
    pub(crate) rows: Vec<FormattedRow>,
    pub(crate) row_meta: Vec<(SentenceId, EntryState)>,
    pub(crate) row_timestamps: Vec<Timestamp>,
    pub(crate) rows_version: u64,
    pub(crate) max_seen_id: Option<SentenceId>,
    pub(crate) live_floor: SentenceId,

    pub(crate) reply_open: bool,
    pub(crate) reply_generating: bool,
    pub(crate) reply_options: Vec<(String, Option<String>)>,
    pub(crate) reply_plain_text: String,
    pub(crate) reply_plain_is_error: bool,
    pub(crate) reply_plain_is_raw: bool,

    pub(crate) copied_index: Option<usize>,
    pub(crate) copied_until: Option<Instant>,

    pub(crate) follow: bool,
    pub(crate) scroll_top: usize,
    pub(crate) last_viewport_height: usize,
    pub(crate) last_total_lines: usize,
    pub(crate) pending_evicted_rows: usize,

    pub(crate) notes_view: NotesView,
    pub(crate) notes_export: ExportState,
    pub(crate) last_pipeline_review: ReviewState,
    pub(crate) review_status: ReviewStatus,
    pub(crate) notes_follow: bool,
    pub(crate) notes_scroll_top: usize,
    pub(crate) notes_viewport_height: usize,
    pub(crate) notes_total_lines: usize,

    pub(crate) notes_pane: bool,
    pub(crate) notes_pane_temp_shown: bool,
    pub(crate) notes_pane_rendered: Option<bool>,
    pub(crate) pending_notes_pane_save: Option<bool>,
    pub(crate) say_pane_enabled: bool,
    pub(crate) say_pane_rendered: Option<bool>,
    pub(crate) pane_sizes: PaneSizes,
    pub(crate) last_live_interior: Option<Rect>,
    pub(crate) active_drag: Option<ActiveSplitterDrag>,
    pub(crate) pending_layout_save: Option<PaneSizes>,
    pub(crate) live_focus: LiveFocus,
    pub(crate) say: SayState,
    pub(crate) selection: LiveSelectionState,
}

impl Default for LiveScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveScreen {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            lang_panel: None,
            lang_panel_value_x: 0,
            history_index: HistoryIndex::new(),
            rows: Vec::new(),
            row_meta: Vec::new(),
            row_timestamps: Vec::new(),
            rows_version: 0,
            max_seen_id: None,
            live_floor: SentenceId(0),
            reply_open: false,
            reply_generating: false,
            reply_options: Vec::new(),
            reply_plain_text: String::new(),
            reply_plain_is_error: false,
            reply_plain_is_raw: false,
            copied_index: None,
            copied_until: None,
            follow: true,
            scroll_top: 0,
            last_viewport_height: 0,
            last_total_lines: 0,
            pending_evicted_rows: 0,
            notes_view: NotesView::default(),
            notes_export: ExportState::Local,
            last_pipeline_review: ReviewState::Idle,
            review_status: ReviewStatus::default(),
            notes_follow: true,
            notes_scroll_top: 0,
            notes_viewport_height: 0,
            notes_total_lines: 0,
            notes_pane: true,
            notes_pane_temp_shown: false,
            notes_pane_rendered: None,
            pending_notes_pane_save: None,
            say_pane_enabled: true,
            say_pane_rendered: None,
            pane_sizes: PaneSizes::default(),
            last_live_interior: None,
            active_drag: None,
            pending_layout_save: None,
            live_focus: LiveFocus::Translation,
            say: SayState::new(),
            selection: LiveSelectionState::default(),
        }
    }
}

impl TuiState {
    /// Applies `SessionUpdate::Languages`, updating caption/target language state and one-shot alerts.
    pub(crate) fn apply_languages_update(&mut self, status: LanguageStatus) -> bool {
        let prev_same = self.is_same_language_in_translate();
        let prev_caption = self.language_status.caption.clone();
        let mut changed = self.language_status != status;
        self.language_status = status;

        match self.language_status.caption.clone() {
            CaptionLocaleState::NeedsRestart { to } => {
                if prev_caption != self.language_status.caption {
                    let name = to.lang().label();
                    self.session_alert = Some(AlertLine {
                        text: format!("Restart Live Captions to switch to {name}"),
                        is_error: false,
                        is_raw: false,
                    });
                    self.lang_alert_active = true;
                    changed = true;
                }
            }
            CaptionLocaleState::Failed { to, reason } => {
                if prev_caption != self.language_status.caption {
                    let name = to.lang().label();
                    self.session_alert = Some(AlertLine {
                        text: format!("Could not switch to {name}: {reason}"),
                        is_error: true,
                        is_raw: false,
                    });
                    self.lang_alert_active = true;
                    changed = true;
                }
            }
            CaptionLocaleState::Set(_) => {
                let now_same = self.is_same_language_in_translate();
                if now_same && !prev_same {
                    self.session_alert = Some(AlertLine {
                        text:
                            "Caption language and target language are the same, so nothing is translated"
                                .to_string(),
                        is_error: false,
                        is_raw: false,
                    });
                    self.lang_alert_active = true;
                    changed = true;
                } else if !now_same && self.lang_alert_active {
                    self.session_alert = None;
                    self.lang_alert_active = false;
                    changed = true;
                }
            }
            CaptionLocaleState::Applying { .. } | CaptionLocaleState::Unknown => {
                if self.lang_alert_active {
                    self.session_alert = None;
                    self.lang_alert_active = false;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Returns whether the Live notes pane preference is enabled (`tui.json` `notes_pane`, L-6).
    #[must_use]
    pub fn notes_pane(&self) -> bool {
        self.live.notes_pane
    }

    /// Sets whether the Live notes pane preference is enabled (`tui.json` `notes_pane`, L-6).
    pub fn set_notes_pane(&mut self, visible: bool) {
        self.live.notes_pane = visible;
        if !visible {
            self.live.notes_pane_temp_shown = false;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            if self.live.live_focus == LiveFocus::Notes {
                self.live.live_focus = LiveFocus::Translation;
            }
        }
    }

    /// Returns `true` when `notes_view` contains at least one keynote, a non-idle summary,
    /// or a non-idle brief review status.
    #[must_use]
    pub fn has_notes_content(&self) -> bool {
        !self.live.notes_view.keynotes.is_empty()
            || !matches!(self.live.notes_view.summary, SummaryState::Idle)
            || !matches!(self.live.notes_view.review, ReviewState::Idle)
    }

    /// Returns `true` when the Live notes pane should be shown if terminal space permits (L-6, L-8).
    ///
    /// When automatic live notes are disabled (`Live notes Off`) and there are no keynotes or
    /// summary to show yet, the pane takes no space even if `notes_pane == true`, unless revealed
    /// explicitly via `n` or `F8`.
    #[must_use]
    pub fn should_show_notes_pane(&self) -> bool {
        if self.live.notes_pane_temp_shown {
            return true;
        }
        if !self.live.notes_pane {
            return false;
        }
        self.settings_status.notes_enabled || self.has_notes_content()
    }

    /// Returns `true` when the Live notes pane is currently visible on screen (L-7).
    #[must_use]
    pub fn is_notes_pane_visible(&self) -> bool {
        self.should_show_notes_pane() && self.live.notes_pane_rendered.unwrap_or(true)
    }

    /// Records whether the latest frame actually rendered the Live notes pane (L-3, L-4, L-7, L-10).
    ///
    /// Resets [`LiveFocus::Notes`] to [`LiveFocus::Translation`] whenever the notes pane is hidden.
    pub(crate) fn set_notes_pane_rendered(&mut self, rendered: bool) {
        self.live.notes_pane_rendered = Some(rendered);
        if !rendered {
            self.live.selection.clear_if_pane(SelectablePane::Notes);
        }
        if !rendered && self.live.live_focus == LiveFocus::Notes {
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns whether the Live Say pane is enabled for rendering (defaults to `false` in M1
    /// until M2 switches `render_framed_live` over to `live_layout`).
    #[must_use]
    pub fn say_pane_enabled(&self) -> bool {
        self.live.say_pane_enabled
    }

    /// Enables or disables rendering the Live Say pane (`say-plan` M1 gate).
    ///
    /// Resets [`LiveFocus::Say`] to [`LiveFocus::Translation`] when disabled.
    pub fn set_say_pane_enabled(&mut self, enabled: bool) {
        self.live.say_pane_enabled = enabled;
        if !enabled {
            self.live.selection.clear_if_pane(SelectablePane::Say);
        }
        if !enabled && self.live.live_focus == LiveFocus::Say {
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns `true` when the Live Say pane is currently visible on screen (`say-plan` 3.4).
    #[must_use]
    pub fn is_say_pane_visible(&self) -> bool {
        self.live.say_pane_enabled && self.live.say_pane_rendered.unwrap_or(true)
    }

    /// Records whether the latest frame actually rendered the Live Say pane.
    ///
    /// Resets [`LiveFocus::Say`] to [`LiveFocus::Translation`] whenever the Say pane is hidden.
    pub(crate) fn set_say_pane_rendered(&mut self, rendered: bool) {
        self.live.say_pane_rendered = Some(rendered);
        if !rendered {
            self.live.selection.clear_if_pane(SelectablePane::Say);
        }
        if !rendered && self.live.live_focus == LiveFocus::Say {
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns the effective focus inside the Live tab (falls back to `Translation` when the
    /// focused pane is hidden, L-7, `say-plan` 3.4).
    #[must_use]
    pub fn live_focus(&self) -> LiveFocus {
        match self.live.live_focus {
            LiveFocus::Translation => LiveFocus::Translation,
            LiveFocus::Notes if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Say if self.is_say_pane_visible() => LiveFocus::Say,
            _ => LiveFocus::Translation,
        }
    }

    /// Updates the focused pane inside the Live tab (hidden panes fall back to `Translation`).
    pub fn set_live_focus(&mut self, focus: LiveFocus) -> bool {
        let target = match focus {
            LiveFocus::Translation => LiveFocus::Translation,
            LiveFocus::Notes if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Say if self.is_say_pane_visible() => LiveFocus::Say,
            _ => LiveFocus::Translation,
        };
        let changed = self.live.live_focus != target;
        self.live.live_focus = target;
        changed
    }

    /// Toggles the Live notes pane (`n` / Korean IME `n`-key alias) and schedules saving
    /// `notes_pane` to `tui.json` (L-6).
    pub fn toggle_notes_pane(&mut self) -> bool {
        if self.should_show_notes_pane() {
            self.live.notes_pane = false;
            self.live.notes_pane_temp_shown = false;
            if self.live.live_focus == LiveFocus::Notes {
                self.live.live_focus = LiveFocus::Translation;
            }
        } else {
            self.live.notes_pane = true;
            // When Live notes is Off and empty, temp_shown reveals the N-C2 notice (L-6).
            self.live.notes_pane_temp_shown =
                !self.settings_status.notes_enabled && !self.has_notes_content();
        }
        self.live.pending_notes_pane_save = Some(self.live.notes_pane);
        true
    }

    /// Returns the Say translation history entries (oldest first, max 30, `say-plan` 3.4).
    #[must_use]
    pub fn say_entries(&self) -> &[SayEntry] {
        &self.live.say.entries
    }

    /// Returns the current unsent text in the Say input buffer.
    #[must_use]
    pub fn say_input(&self) -> &str {
        &self.live.say.input
    }

    /// Returns the editing cursor byte offset inside [`Self::say_input`].
    #[must_use]
    pub fn say_cursor_byte(&self) -> usize {
        self.live.say.cursor_byte
    }

    /// Returns the terminal `(x, y)` cursor position set during the last render while Say is focused.
    #[must_use]
    pub fn say_cursor_position(&self) -> Option<(u16, u16)> {
        self.live.say.cursor_pos
    }

    /// Clears the cached Say cursor position (called before each frame draw).
    pub(crate) fn clear_say_cursor_position(&mut self) {
        self.live.say.cursor_pos = None;
    }

    /// Returns the [`ComposeId`] currently showing `"Copied"`, if any.
    #[must_use]
    pub fn say_copied_id(&self) -> Option<ComposeId> {
        self.live.say.copied_id
    }

    /// Returns whether the Say list viewport is currently following the newest entry.
    #[must_use]
    pub fn is_say_following(&self) -> bool {
        self.live.say.follow
    }

    /// Returns the current top scroll line offset of the Say list.
    #[must_use]
    pub fn say_scroll_top(&self) -> usize {
        self.live.say.scroll_top
    }

    /// Scrolls the Say entry list upward by `delta` rows.
    pub fn say_scroll_up(&mut self, delta: usize) -> bool {
        self.live.say.scroll_up(delta)
    }

    /// Scrolls the Say entry list downward by `delta` rows.
    pub fn say_scroll_down(&mut self, delta: usize) -> bool {
        self.live.say.scroll_down(delta)
    }

    /// Inserts a plain character into the Say input buffer (K-4 free-text path).
    pub(crate) fn handle_say_char(&mut self, ch: char) -> (bool, crate::state::TuiAction) {
        (self.live.say.insert_char(ch), crate::state::TuiAction::None)
    }

    /// Takes a pending `notes_pane` value to persist into `tui.json`, if toggled via `n` (L-6).
    pub fn take_pending_notes_pane_save(&mut self) -> Option<bool> {
        self.live.pending_notes_pane_save.take()
    }

    /// Returns the current Live-tab pane size preferences (`say-plan` 3.5).
    #[must_use]
    pub fn pane_sizes(&self) -> PaneSizes {
        self.live.pane_sizes
    }

    /// Applies Live-tab pane size preferences (typically loaded from `tui.json` at startup).
    pub fn set_pane_sizes(&mut self, sizes: PaneSizes) {
        self.live.pane_sizes = sizes;
    }

    /// Takes a pending layout snapshot to persist into `tui.json` once after a splitter drag
    /// ends or a splitter is double-clicked to reset (`say-plan` 3.5).
    pub fn take_pending_layout_save(&mut self) -> Option<PaneSizes> {
        self.live.pending_layout_save.take()
    }

    /// Returns the layout visibility flags passed into [`crate::layout::live_layout`].
    #[must_use]
    pub(crate) fn live_layout_flags(&self) -> LiveLayoutFlags {
        LiveLayoutFlags {
            show_notes: self.should_show_notes_pane(),
            show_say: self.live.say_pane_enabled,
            lang_panel_open: self.is_lang_panel_open(),
            reply_open: self.is_reply_open(),
        }
    }

    /// Records the most recently rendered framed Live interior rectangle for splitter drag math.
    pub(crate) fn set_last_live_interior(&mut self, interior: Rect) {
        self.live.last_live_interior = Some(interior);
    }

    /// Cancels any in-progress splitter drag without persisting.
    pub(crate) fn cancel_splitter_drag(&mut self) {
        self.live.active_drag = None;
    }

    /// Records the starting column of the value text inside the F10 language panel.
    pub(crate) fn set_lang_panel_value_x(&mut self, x: u16) {
        self.live.lang_panel_value_x = x;
    }

    /// Returns the starting column of the value text inside the F10 language panel.
    pub(crate) fn lang_panel_value_x(&self) -> u16 {
        self.live.lang_panel_value_x
    }

    /// Returns `true` when the F10 language selection panel is currently open (U-L1).
    #[must_use]
    pub fn is_lang_panel_open(&self) -> bool {
        self.live.lang_panel.is_some()
    }

    /// Returns the open F10 language selection panel state, if open (U-L1).
    #[must_use]
    pub fn lang_panel(&self) -> Option<&LangPanelState> {
        self.live.lang_panel.as_ref()
    }

    /// Returns the formatted history rows in chronological order (oldest first).
    #[must_use]
    pub fn rows(&self) -> &[FormattedRow] {
        &self.live.rows
    }

    /// Returns whether the history viewport is currently following the newest entry.
    #[must_use]
    pub fn is_following(&self) -> bool {
        self.live.follow
    }

    /// Returns the current top scroll line offset inside the virtual history buffer.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.live.scroll_top
    }

    /// Returns `true` when the structured reply area is visible.
    #[must_use]
    pub fn is_reply_open(&self) -> bool {
        self.live.reply_open && !self.live.reply_generating
    }

    /// Returns `true` while a reply suggestion is being generated.
    #[must_use]
    pub fn is_reply_generating(&self) -> bool {
        self.live.reply_generating
    }

    /// Returns the currently loaded structured reply `(text, optional_gloss)` pairs.
    #[must_use]
    pub fn reply_options(&self) -> &[(String, Option<String>)] {
        &self.live.reply_options
    }

    /// Returns the index of the reply option currently showing `"Copied"`, if any.
    #[must_use]
    pub fn copied_index(&self) -> Option<usize> {
        self.live.copied_index
    }

    /// Returns the deadline when the `"Copied"` indicator expires, if active.
    #[must_use]
    pub fn copied_until(&self) -> Option<Instant> {
        self.live.copied_until
    }

    /// Returns the latest [`NotesView`] snapshot pushed by the pipeline (`notes-plan` N-U2).
    #[must_use]
    pub fn notes_view(&self) -> &NotesView {
        &self.live.notes_view
    }

    /// Returns the latest [`ExportState`] for the current note (`notes-plan` N-C7).
    #[must_use]
    pub fn notes_export(&self) -> &ExportState {
        &self.live.notes_export
    }

    /// Returns the latest pending-review count pushed to the UI (`review-plan` 4.1, R-18).
    #[must_use]
    pub fn review_status(&self) -> ReviewStatus {
        self.live.review_status
    }

    /// Returns whether the Notes tab viewport is currently following the bottom (`notes-plan` N-U3).
    #[must_use]
    pub fn is_notes_following(&self) -> bool {
        self.live.notes_follow
    }

    /// Returns the current top scroll line offset on the Notes tab (`notes-plan` N-U3).
    #[must_use]
    pub fn notes_scroll_top(&self) -> usize {
        self.live.notes_scroll_top
    }

    /// Applies one [`UiUpdate`] to the live screen state.
    pub fn apply_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::HistoryLoaded(entries) => {
                for entry in &entries {
                    self.live.max_seen_id = Some(match self.live.max_seen_id {
                        Some(prev) => prev.max(entry.id),
                        None => entry.id,
                    });
                }
                let start = self.live.history_index.load(&entries);
                let mut rows = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut row_meta = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut row_timestamps = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut seen: HashMap<SentenceId, usize> = HashMap::new();
                for entry in &entries[start..] {
                    let row = format_entry(entry, self.local_offset);
                    if let Some(&pos) = seen.get(&entry.id) {
                        rows[pos] = row;
                        row_meta[pos] = (entry.id, entry.state);
                        row_timestamps[pos] = entry.at;
                    } else {
                        seen.insert(entry.id, rows.len());
                        rows.push(row);
                        row_meta.push((entry.id, entry.state));
                        row_timestamps.push(entry.at);
                    }
                }
                self.live.rows = rows;
                self.live.row_meta = row_meta;
                self.live.row_timestamps = row_timestamps;
                self.live.rows_version = self.live.rows_version.wrapping_add(1);
                self.live
                    .selection
                    .clear_if_pane(SelectablePane::Translation);
                if self.live.live_floor > SentenceId(0) {
                    self.retain_rows_from_floor();
                }
                self.live.follow = true;
                self.live.pending_evicted_rows = 0;
            }
            UiUpdate::EntryUpsert(entry) => {
                self.live.max_seen_id = Some(match self.live.max_seen_id {
                    Some(prev) => prev.max(entry.id),
                    None => entry.id,
                });
                if entry.id < self.live.live_floor {
                    return;
                }
                let row = format_entry(&entry, self.local_offset);
                match self.live.history_index.upsert(entry.id) {
                    UpsertAction::Replaced { index } => {
                        if index < self.live.rows.len() {
                            self.live.rows[index] = row;
                            self.live.row_meta[index] = (entry.id, entry.state);
                            if index < self.live.row_timestamps.len() {
                                self.live.row_timestamps[index] = entry.at;
                            }
                            self.live.rows_version = self.live.rows_version.wrapping_add(1);
                        }
                    }
                    UpsertAction::Appended { evicted } => {
                        if evicted > 0 {
                            let drop_n = evicted.min(self.live.rows.len());
                            self.live.rows.drain(0..drop_n);
                            self.live.row_meta.drain(0..drop_n);
                            let drop_ts = drop_n.min(self.live.row_timestamps.len());
                            self.live.row_timestamps.drain(0..drop_ts);
                            self.live.selection.on_translation_rows_evicted(drop_n);
                            if !self.live.follow {
                                self.live.pending_evicted_rows =
                                    self.live.pending_evicted_rows.saturating_add(drop_n);
                            }
                        }
                        self.live.rows.push(row);
                        self.live.row_meta.push((entry.id, entry.state));
                        self.live.row_timestamps.push(entry.at);
                        self.live.rows_version = self.live.rows_version.wrapping_add(1);
                    }
                }
            }
            UiUpdate::Reply(reply_state) => {
                self.apply_reply(&reply_state);
            }
            UiUpdate::Stats(stats) => {
                self.last_stats = stats;
            }
            UiUpdate::Source(status) => {
                let (banner, is_error) = format_source_banner(&status);
                self.source_banner = banner;
                self.source_banner_error = is_error;
            }
            UiUpdate::Notice(text) => {
                self.notice_text = text;
            }
            UiUpdate::Notes(mut view) => {
                if view.id != self.live.notes_view.id {
                    self.live.notes_follow = true;
                    self.live.notes_scroll_top = 0;
                    if view.id.is_none() {
                        self.live.notes_export = ExportState::Local;
                    }
                    self.live.last_pipeline_review = view.review.clone();
                } else if view.review != self.live.last_pipeline_review {
                    self.live.last_pipeline_review = view.review.clone();
                } else {
                    // Preserve any asynchronous NotesReview state pushed by NotesService
                    // when pipeline refreshes lines/keynotes without changing review state.
                    view.review = self.live.notes_view.review.clone();
                }
                self.live.notes_view = view;
            }
            UiUpdate::NotesExport(export) => {
                self.live.notes_export = export;
            }
            UiUpdate::NotesReview { id, state } => {
                if self.live.notes_view.id.as_ref() == Some(&id) {
                    self.live.notes_view.review = state;
                }
            }
            UiUpdate::ReviewStatus(status) => {
                self.live.review_status = status;
            }
            UiUpdate::Compose { id, state } => {
                let _ = self.live.say.apply_compose(id, state);
            }
            UiUpdate::HistoryOlder { .. } | UiUpdate::PreviousNote(_) | UiUpdate::SaveResult(_) => {
            }
        }
    }

    fn apply_reply(&mut self, state: &ReplyState) {
        self.live.copied_index = None;
        self.live.copied_until = None;
        match format_reply_state(state) {
            FormattedReply::Idle => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
            }
            FormattedReply::Generating => {
                self.live.reply_open = false;
                if !self.live.reply_generating {
                    self.throbber_state = ThrobberState::default();
                    self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                }
                self.live.reply_generating = true;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
            }
            FormattedReply::Structured { replies } => {
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
                self.live.reply_options = replies;
                self.live.reply_open = true;
            }
            FormattedReply::Raw { text } => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text = text;
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = true;
            }
            FormattedReply::Failed { message } => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text = message;
                self.live.reply_plain_is_error = true;
                self.live.reply_plain_is_raw = false;
            }
        }
    }

    /// Updates scroll geometry metrics computed by the renderer for the Live screen and returns
    /// the effective `scroll_top` offset to draw.
    pub(crate) fn sync_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.live.last_total_lines = total_lines;
        self.live.last_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);

        if self.live.pending_evicted_rows > 0 {
            let approx_evicted_lines = self.live.pending_evicted_rows.saturating_mul(3);
            self.live.scroll_top = self.live.scroll_top.saturating_sub(approx_evicted_lines);
            self.live.pending_evicted_rows = 0;
        }

        if self.live.follow || self.live.scroll_top > max_scroll {
            self.live.scroll_top = max_scroll;
        }
        self.live.scroll_top
    }

    /// Updates Notes tab scroll geometry computed by the renderer and returns the effective
    /// `notes_scroll_top` offset (`notes-plan` N-U3).
    pub(crate) fn sync_notes_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.live.notes_total_lines = total_lines;
        self.live.notes_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if self.live.notes_follow || self.live.notes_scroll_top > max_scroll {
            self.live.notes_scroll_top = max_scroll;
        }
        self.live.notes_scroll_top
    }

    /// Returns the monotonic live-view floor (`SentenceId` below which incoming upserts are dropped).
    #[must_use]
    pub fn live_floor(&self) -> SentenceId {
        self.live.live_floor
    }

    /// Clears completed sentences from the live view while preserving any contiguous trailing
    /// `EntryState::Open` sentences, resets scroll to bottom-follow, closes the reply dock,
    /// advances the monotonic `live_floor`, and returns `keep_from` for [`UiCommand::ClearLive`]
    /// (docs/live-clear-plan.md 3.3, L-2, L-3).
    pub fn clear_live(&mut self) -> SentenceId {
        let mut trailing_open_start: Option<usize> = None;
        for idx in (0..self.live.row_meta.len()).rev() {
            if self.live.row_meta[idx].1 == EntryState::Open {
                trailing_open_start = Some(idx);
            } else {
                break;
            }
        }

        let keep_from = match trailing_open_start {
            Some(idx) => self.live.row_meta[idx].0,
            None => match self.live.max_seen_id {
                Some(max_id) => max_id.next(),
                None => SentenceId(0),
            },
        };

        if keep_from > self.live.live_floor {
            self.live.live_floor = keep_from;
        }
        self.retain_rows_from_floor();

        self.live.follow = true;
        self.live.scroll_top = 0;
        self.live.pending_evicted_rows = 0;

        self.live.reply_open = false;
        self.live.reply_generating = false;
        self.next_spinner_tick = None;
        self.live.reply_options.clear();
        self.live.reply_plain_text.clear();
        self.live.reply_plain_is_error = false;
        self.live.reply_plain_is_raw = false;
        self.live.copied_index = None;
        self.live.copied_until = None;
        self.live.lang_panel = None;
        self.live
            .selection
            .clear_if_pane(SelectablePane::Translation);

        self.live.live_floor
    }

    fn retain_rows_from_floor(&mut self) {
        self.live.history_index.retain_from(self.live.live_floor);
        let mut next_rows = Vec::with_capacity(self.live.rows.len());
        let mut next_meta = Vec::with_capacity(self.live.row_meta.len());
        let mut next_ts = Vec::with_capacity(self.live.row_timestamps.len());
        let ts_iter = self
            .live
            .row_timestamps
            .drain(..)
            .chain(std::iter::repeat(Timestamp::from_millis(0)));
        for ((row, meta), ts) in self
            .live
            .rows
            .drain(..)
            .zip(self.live.row_meta.drain(..))
            .zip(ts_iter)
        {
            if meta.0 >= self.live.live_floor {
                next_rows.push(row);
                next_meta.push(meta);
                next_ts.push(ts);
            }
        }
        self.live.rows = next_rows;
        self.live.row_meta = next_meta;
        self.live.row_timestamps = next_ts;
        self.live.rows_version = self.live.rows_version.wrapping_add(1);
    }

    /// Requests a reply suggestion (used by keyboard `r`/`R`/Korean IME alias and global hotkey).
    ///
    /// Returns `Some(UiCommand::RequestReply)` unless a reply is already generating.
    pub fn trigger_reply_request(&self) -> Option<UiCommand> {
        if self.live.reply_generating {
            None
        } else {
            Some(UiCommand::RequestReply)
        }
    }

    /// Scrolls the notes pane to the top (`Home`, `liveui-plan` L-7).
    pub fn notes_scroll_home(&mut self) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = if self.live.notes_follow {
            max_scroll
        } else {
            self.live.notes_scroll_top.min(max_scroll)
        };
        let next_follow = max_scroll == 0;
        let changed = prev_top != 0 || self.live.notes_follow != next_follow;
        self.live.notes_scroll_top = 0;
        self.live.notes_follow = next_follow;
        changed
    }

    /// Scrolls the notes pane to the bottom and re-engages auto-follow.
    pub fn notes_scroll_end(&mut self) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let changed = !self.live.notes_follow || self.live.notes_scroll_top != max_scroll;
        self.live.notes_follow = true;
        self.live.notes_scroll_top = max_scroll;
        changed
    }

    /// Scrolls the notes pane upward by `delta` rows, disengaging auto-follow if moved above bottom.
    pub fn notes_scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = if self.live.notes_follow {
            max_scroll
        } else {
            self.live.notes_scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.live.notes_follow;
        self.live.notes_scroll_top = next_top;
        if next_top < max_scroll {
            self.live.notes_follow = false;
        }
        next_top != prev_top || self.live.notes_follow != was_follow
    }

    /// Scrolls the notes pane downward by `delta` rows, re-engaging auto-follow at bottom.
    pub fn notes_scroll_down(&mut self, delta: usize) -> bool {
        if self.live.notes_follow {
            return false;
        }
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = self.live.notes_scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.live.notes_scroll_top = next_top;
        if next_top >= max_scroll {
            self.live.notes_follow = true;
        }
        next_top != prev_top || self.live.notes_follow
    }

    pub(crate) fn scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let prev_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.live.follow;
        self.live.scroll_top = next_top;
        if next_top < max_scroll {
            self.live.follow = false;
        }
        next_top != prev_top || self.live.follow != was_follow
    }

    pub(crate) fn scroll_down(&mut self, delta: usize) -> bool {
        if self.live.follow {
            return false;
        }
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let prev_top = self.live.scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.live.scroll_top = next_top;
        if next_top >= max_scroll {
            self.live.follow = true;
        }
        next_top != prev_top || self.live.follow
    }
}
