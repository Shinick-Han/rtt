//! Live translation, notes pane, reply dock, and language panel screen.

pub(crate) mod coach_panel;
pub(crate) mod keys;
pub(crate) mod lang_panel;
pub(crate) mod memo_input;
pub(crate) mod mouse;
pub(crate) mod notes;
#[cfg(test)]
mod pin_tests;
pub(crate) mod render;
pub(crate) mod reply;
pub(crate) mod save;
pub(crate) mod say;
pub(crate) mod speakers;
#[cfg(test)]
mod tests;
pub(crate) mod timeline_bar;

use std::collections::HashMap;
use std::time::Instant;

use ratatui::layout::Rect;
use rtt_core::{
    Annotation, ComposeId, EntryState, ExportState, KeynoteKind, LogEntry, NotesView, ReplyState,
    ReviewState, ReviewStatus, SentenceId, SpeakerSummary, SummaryState, Timestamp, UiCommand,
    UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use rtt_uicommon::format::{
    format_entry, format_reply_state, format_source_banner, FormattedReply, FormattedRow,
};
use rtt_uicommon::history::{HistoryIndex, UpsertAction, MAX_HISTORY_ENTRIES};
use throbber_widgets_tui::ThrobberState;
use time::{OffsetDateTime, UtcOffset};

use crate::hit::{HitTarget, MouseInput, ScrollTarget};
use crate::layout::{LiveLayoutFlags, PaneSizes, Splitter};
use crate::screens::live::memo_input::{normalize_pin_text, MemoInputState, PIN_EMPTY_NOTICE};
use crate::screens::live::save::{format_save_outcome, SavePanelState};
use crate::screens::live::say::{SayEntry, SayState};
use crate::screens::live::speakers::SpeakerPopupState;
use crate::screens::live::timeline_bar::{
    TimelineBarLayout, TimelineCache, TimelineDragState, TimelinePopover,
};
use crate::selection::{extract_selected_text, LiveSelectionState, PaneViewport, SelectablePane};
use crate::state::{
    AlertLine, LangPanelState, LiveFocus, TuiAction, TuiState, SPINNER_TICK_INTERVAL,
};

/// Number of older history entries requested per scroll-top page (`keep-plan` 3.3).
pub const OLDER_HISTORY_PAGE_LIMIT: u32 = 300;

/// Muted top banner shown while an older history page is loading (`keep-plan` 3.3).
pub const HISTORY_LOADING_TEXT: &str = "Loading earlier…";

/// Muted top banner shown once the oldest persisted history entry is loaded (`keep-plan` 3.3).
pub const HISTORY_START_TEXT: &str = "Start of saved history";

/// Muted divider separating same-day loaded older history from current-run entries (`keep-plan` 9 K-2).
pub const HISTORY_EARLIER_DIVIDER: &str = "── Earlier ──";

const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Returns the local `(year, month, day)` tuple for UTC timestamp `ts` at `offset`.
pub(crate) fn local_ymd(ts: Timestamp, offset: UtcOffset) -> Option<(i32, u8, u8)> {
    let nanos = i128::from(ts.as_millis()).checked_mul(1_000_000)?;
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .ok()?
        .to_offset(offset);
    Some((dt.year(), u8::from(dt.month()), dt.day()))
}

/// Formats a local `(year, month, day)` date as `"── Nov 28 ──"` (`keep-plan` 3.3).
pub(crate) fn format_date_divider_ymd((_, month, day): (i32, u8, u8)) -> String {
    let m = SHORT_MONTHS
        .get(usize::from(month.saturating_sub(1)))
        .copied()
        .unwrap_or("???");
    format!("── {m} {day} ──")
}

/// Formats a UTC timestamp at `offset` as `"Nov 29 14:36"` for the previous-note header.
pub(crate) fn format_month_day_hm(ts: Timestamp, offset: UtcOffset) -> Option<String> {
    let nanos = i128::from(ts.as_millis()).checked_mul(1_000_000)?;
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .ok()?
        .to_offset(offset);
    let m = SHORT_MONTHS
        .get(usize::from(u8::from(dt.month()).saturating_sub(1)))
        .copied()?;
    Some(format!(
        "{m} {} {:02}:{:02}",
        dt.day(),
        dt.hour(),
        dt.minute()
    ))
}

/// Per-row metadata aligned 1:1 with [`LiveScreen::rows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowMeta {
    pub(crate) id: SentenceId,
    pub(crate) at: Timestamp,
    pub(crate) state: EntryState,
    pub(crate) is_older: bool,
}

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
    pub(crate) coach_panel: Option<coach_panel::CoachPickerState>,
    pub(crate) coach_error: Option<AlertLine>,
    pub(crate) lang_panel_value_x: u16,
    pub(crate) save_panel: Option<SavePanelState>,
    pub(crate) save_in_flight: bool,
    pub(crate) save_alert: Option<AlertLine>,
    pub(crate) history_index: HistoryIndex,
    pub(crate) rows: Vec<FormattedRow>,
    pub(crate) row_meta: Vec<RowMeta>,
    pub(crate) rows_version: u64,
    pub(crate) max_seen_id: Option<SentenceId>,
    pub(crate) live_floor: SentenceId,
    pub(crate) history_loading_older: bool,
    pub(crate) show_loading_banner: bool,
    pub(crate) history_reached_start: bool,
    pub(crate) history_load_disabled: bool,
    pub(crate) startup_history_pending: bool,
    pub(crate) startup_history_requested: bool,
    pub(crate) row_line_starts: Vec<usize>,
    pub(crate) pending_scroll_anchor: Option<(usize, usize)>,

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
    pub(crate) previous_note: Option<NotesView>,
    pub(crate) previous_note_dismissed: bool,
    pub(crate) notes_export: ExportState,
    pub(crate) last_pipeline_review: ReviewState,
    pub(crate) review_status: ReviewStatus,
    pub(crate) notes_follow: bool,
    pub(crate) notes_scroll_top: usize,
    pub(crate) notes_viewport_height: usize,
    pub(crate) notes_total_lines: usize,
    pub(crate) summary_scroll_top: usize,
    pub(crate) summary_viewport_height: usize,
    pub(crate) summary_total_lines: usize,
    pub(crate) summary_pane_rendered: Option<bool>,
    pub(crate) last_summary_rect: Option<Rect>,

    pub(crate) notes_pane: bool,
    pub(crate) notes_pane_temp_shown: bool,
    pub(crate) notes_pane_rendered: Option<bool>,
    pub(crate) pending_notes_pane_save: Option<bool>,
    pub(crate) say_pane_enabled: bool,
    pub(crate) say_pane_rendered: Option<bool>,
    pub(crate) pane_sizes: PaneSizes,
    pub(crate) last_live_interior: Option<Rect>,
    pub(crate) active_drag: Option<ActiveSplitterDrag>,
    pub(crate) active_scrollbar_drag: Option<ScrollTarget>,
    pub(crate) sb_translation: Option<Rect>,
    pub(crate) sb_keynotes: Option<Rect>,
    pub(crate) sb_summary: Option<Rect>,
    pub(crate) sb_say: Option<Rect>,
    pub(crate) pending_layout_save: Option<PaneSizes>,
    pub(crate) live_focus: LiveFocus,
    pub(crate) say: SayState,
    pub(crate) memo_input: Option<MemoInputState>,
    pub(crate) memo_cursor_pos: Option<(u16, u16)>,
    /// Other-side speakers of the current session, most recent first (M3).
    pub(crate) speakers: Vec<SpeakerSummary>,
    /// Open `p` speaker naming popup (M3).
    pub(crate) speaker_popup: Option<SpeakerPopupState>,
    pub(crate) selected_note_item: Option<usize>,
    pub(crate) pending_note_delete: Option<usize>,
    pub(crate) note_item_line_ranges: Vec<(usize, usize)>,
    pub(crate) selection: LiveSelectionState,
    pub(crate) timeline_range: Option<(Timestamp, Timestamp)>,
    pub(crate) timeline_cache: TimelineCache,
    pub(crate) timeline_bar_layout: Option<TimelineBarLayout>,
    pub(crate) timeline_drag: Option<TimelineDragState>,
    pub(crate) loaded_annotations: Vec<Annotation>,
    pub(crate) annot_requested_from: Option<Timestamp>,
    pub(crate) annot_version: u64,
    pub(crate) timeline_popover: Option<TimelinePopover>,
    pub(crate) timeline_popover_rect: Option<Rect>,
    pub(crate) timeline_popover_items: Vec<(Rect, Timestamp)>,
}

impl Default for LiveScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveScreen {
    /// Text editor fed by `KeyContext::LiveMemo`: the speaker popup's name input, else the memo
    /// input line.
    pub(crate) fn active_input_mut(&mut self) -> Option<&mut MemoInputState> {
        match self.speaker_popup.as_mut() {
            Some(popup) => Some(&mut popup.input),
            None => self.memo_input.as_mut(),
        }
    }

    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            lang_panel: None,
            coach_panel: None,
            coach_error: None,
            lang_panel_value_x: 0,
            save_panel: None,
            save_in_flight: false,
            save_alert: None,
            history_index: HistoryIndex::new(),
            rows: Vec::new(),
            row_meta: Vec::new(),
            rows_version: 0,
            max_seen_id: None,
            live_floor: SentenceId(0),
            history_loading_older: false,
            show_loading_banner: false,
            history_reached_start: false,
            history_load_disabled: false,
            startup_history_pending: false,
            startup_history_requested: false,
            row_line_starts: Vec::new(),
            pending_scroll_anchor: None,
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
            previous_note: None,
            previous_note_dismissed: false,
            notes_export: ExportState::Local,
            last_pipeline_review: ReviewState::Idle,
            review_status: ReviewStatus::default(),
            notes_follow: true,
            notes_scroll_top: 0,
            notes_viewport_height: 0,
            notes_total_lines: 0,
            summary_scroll_top: 0,
            summary_viewport_height: 0,
            summary_total_lines: 0,
            summary_pane_rendered: None,
            last_summary_rect: None,
            notes_pane: true,
            notes_pane_temp_shown: false,
            notes_pane_rendered: None,
            pending_notes_pane_save: None,
            say_pane_enabled: true,
            say_pane_rendered: None,
            pane_sizes: PaneSizes::default(),
            last_live_interior: None,
            active_drag: None,
            active_scrollbar_drag: None,
            sb_translation: None,
            sb_keynotes: None,
            sb_summary: None,
            sb_say: None,
            pending_layout_save: None,
            live_focus: LiveFocus::Translation,
            say: SayState::new(),
            memo_input: None,
            memo_cursor_pos: None,
            speakers: Vec::new(),
            speaker_popup: None,
            selected_note_item: None,
            pending_note_delete: None,
            note_item_line_ranges: Vec::new(),
            selection: LiveSelectionState::default(),
            timeline_range: None,
            timeline_cache: TimelineCache::default(),
            timeline_bar_layout: None,
            timeline_drag: None,
            loaded_annotations: Vec::new(),
            annot_requested_from: None,
            annot_version: 0,
            timeline_popover: None,
            timeline_popover_rect: None,
            timeline_popover_items: Vec::new(),
        }
    }

    /// Returns the currently selected range on the bottom timeline bar, if any (`timeline-plan` C0-3).
    #[must_use]
    pub(crate) const fn timeline_range(&self) -> Option<(Timestamp, Timestamp)> {
        self.timeline_range
    }
}

impl TuiState {
    /// Applies `SessionUpdate::Languages`, updating caption/target language state and one-shot alerts.
    pub(crate) fn apply_languages_update(&mut self, status: LanguageStatus) -> bool {
        let prev_same = self.is_same_language_in_translate();
        let prev_caption = self.language_status.caption.clone();
        let (prev_selected_caption, _) = keys::resolve_lang_panel_caption(&self.language_status);
        let mut changed = self.language_status != status;
        self.language_status = status;
        if self.sync_lang_panel_with_languages(prev_selected_caption) {
            changed = true;
        }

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
                if self.refresh_same_language_alert(prev_same) {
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
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            if matches!(self.live.live_focus, LiveFocus::Notes | LiveFocus::Summary) {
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
        self.settings_status.notes_enabled
            || self.has_notes_content()
            || self.is_showing_previous_note()
    }

    /// Returns the previous-run read-only [`NotesView`], if received at startup (`keep-plan` 3.3).
    #[must_use]
    pub fn previous_note(&self) -> Option<&NotesView> {
        self.live.previous_note.as_ref()
    }

    /// Returns `true` when the Notes pane is currently displaying the read-only previous note
    /// because the current note has neither key points nor a summary (`keep-plan` 3.3).
    #[must_use]
    pub fn is_showing_previous_note(&self) -> bool {
        self.live.previous_note.is_some() && !self.has_notes_content()
    }

    /// Returns `true` when the Live notes pane is currently visible on screen (L-7).
    #[must_use]
    pub fn is_notes_pane_visible(&self) -> bool {
        self.should_show_notes_pane() && self.live.notes_pane_rendered.unwrap_or(true)
    }

    /// Returns `true` when the split summary sub-pane inside Notes is currently visible on screen
    /// (`notesplit-plan` 3.4).
    #[must_use]
    pub fn is_summary_pane_visible(&self) -> bool {
        self.is_notes_pane_visible()
            && self.has_visible_summary()
            && self.live.summary_pane_rendered.unwrap_or(true)
    }

    /// Records whether the latest frame actually rendered the Live notes pane (L-3, L-4, L-7, L-10).
    ///
    /// Resets [`LiveFocus::Notes`] and [`LiveFocus::Summary`] to [`LiveFocus::Translation`]
    /// whenever the notes pane is hidden.
    pub(crate) fn set_notes_pane_rendered(&mut self, rendered: bool) {
        self.live.notes_pane_rendered = Some(rendered);
        if !rendered {
            self.live.summary_pane_rendered = Some(false);
            self.live.last_summary_rect = None;
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            self.live.selection.summary.viewport = PaneViewport::default();
        }
        if !rendered && matches!(self.live.live_focus, LiveFocus::Notes | LiveFocus::Summary) {
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Records whether the latest frame rendered the split summary sub-pane and its outer rect
    /// (`notesplit-plan` 3.4).
    ///
    /// When the summary sub-pane disappears while focused, focus falls back to [`LiveFocus::Notes`]
    /// (or [`LiveFocus::Translation`] if Notes itself is hidden).
    pub(crate) fn set_summary_pane_rendered(&mut self, rendered: bool, rect: Option<Rect>) {
        self.live.summary_pane_rendered = Some(rendered);
        self.live.last_summary_rect = if rendered { rect } else { None };
        if !rendered {
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            self.live.selection.summary.viewport = PaneViewport::default();
            if self.live.live_focus == LiveFocus::Summary {
                self.live.live_focus = if self.is_notes_pane_visible() {
                    LiveFocus::Notes
                } else {
                    LiveFocus::Translation
                };
            }
        }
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

    /// Returns the effective focus inside the Live tab (falls back to `Notes` when Summary is
    /// hidden, or `Translation` when the focused pane is hidden, L-7, `say-plan` 3.4, `notesplit-plan` 3.4).
    #[must_use]
    pub fn live_focus(&self) -> LiveFocus {
        match self.live.live_focus {
            LiveFocus::Translation => LiveFocus::Translation,
            LiveFocus::Notes if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Summary if self.is_summary_pane_visible() => LiveFocus::Summary,
            LiveFocus::Summary if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Say if self.is_say_pane_visible() => LiveFocus::Say,
            _ => LiveFocus::Translation,
        }
    }

    /// Updates the focused pane inside the Live tab (hidden Summary falls back to `Notes`, other
    /// hidden panes fall back to `Translation`).
    pub fn set_live_focus(&mut self, focus: LiveFocus) -> bool {
        let target = match focus {
            LiveFocus::Translation => LiveFocus::Translation,
            LiveFocus::Notes if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Summary if self.is_summary_pane_visible() => LiveFocus::Summary,
            LiveFocus::Summary if self.is_notes_pane_visible() => LiveFocus::Notes,
            LiveFocus::Say if self.is_say_pane_visible() => LiveFocus::Say,
            _ => LiveFocus::Translation,
        };
        let changed = self.live.live_focus != target;
        self.live.live_focus = target;
        if target != LiveFocus::Notes {
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
        }
        changed
    }

    /// Toggles the Live notes pane (`n` / Korean IME `n`-key alias) and schedules saving
    /// `notes_pane` to `tui.json` (L-6).
    pub fn toggle_notes_pane(&mut self) -> bool {
        if self.should_show_notes_pane() {
            self.live.notes_pane = false;
            self.live.notes_pane_temp_shown = false;
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            if matches!(self.live.live_focus, LiveFocus::Notes | LiveFocus::Summary) {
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

    /// Returns `true` when the currently displayed note (previous note or current note) has a
    /// non-idle summary or brief review (`notesplit-plan` 3.5).
    #[must_use]
    pub fn has_visible_summary(&self) -> bool {
        let view = if self.is_showing_previous_note() {
            self.live
                .previous_note
                .as_ref()
                .unwrap_or(&self.live.notes_view)
        } else {
            &self.live.notes_view
        };
        !matches!(view.summary, SummaryState::Idle) || !matches!(view.review, ReviewState::Idle)
    }

    /// Returns the layout visibility flags passed into [`crate::layout::live_layout`].
    #[must_use]
    pub(crate) fn live_layout_flags(&self) -> LiveLayoutFlags {
        LiveLayoutFlags {
            show_notes: self.should_show_notes_pane(),
            show_say: self.live.say_pane_enabled,
            lang_panel_open: self.is_lang_panel_open() || self.is_save_panel_open(),
            reply_open: self.is_reply_open(),
            has_summary: self.has_visible_summary(),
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

    /// Returns `true` when the `Ctrl+S` Live save panel is currently open (`keep-plan` 3.4).
    #[must_use]
    pub fn is_save_panel_open(&self) -> bool {
        self.live.save_panel.is_some()
    }

    /// Returns the open `Ctrl+S` Live save panel state, if open (`keep-plan` 3.4).
    #[must_use]
    pub fn save_panel(&self) -> Option<&SavePanelState> {
        self.live.save_panel.as_ref()
    }

    /// Returns `true` while a `SaveLive` request is awaiting `UiUpdate::SaveResult` (`keep-plan` 3.4).
    #[must_use]
    pub fn is_save_in_flight(&self) -> bool {
        self.live.save_in_flight
    }

    /// Returns `true` while an older history page request is in flight (`keep-plan` 3.3).
    #[must_use]
    pub fn is_loading_older_history(&self) -> bool {
        self.live.history_loading_older
    }

    /// Returns `true` once the oldest persisted history entry has been loaded (`keep-plan` 3.3).
    #[must_use]
    pub fn has_reached_history_start(&self) -> bool {
        self.live.history_reached_start
    }

    /// Opens the `Ctrl+S` Live save panel unless a save request is already in flight (`keep-plan` 3.4).
    pub(crate) fn open_save_panel(&mut self) -> bool {
        if self.live.save_in_flight {
            return false;
        }
        self.live.reply_open = false;
        self.live.copied_index = None;
        self.live.copied_until = None;
        self.live.lang_panel = None;
        self.live.memo_input = None;
        self.live.pending_note_delete = None;
        self.live.save_alert = None;
        let selection_opt = self.selection_time_range().map(|(from, to)| {
            let lines = self
                .live
                .row_meta
                .iter()
                .filter(|m| m.at >= from && m.at <= to)
                .count()
                .max(1);
            (from, to, lines)
        });
        self.live.save_panel = Some(SavePanelState::with_selection(selection_opt));
        true
    }

    /// Confirms the highlighted save option, closing the save panel and emitting `UiCommand::SaveLive`.
    pub(crate) fn confirm_save_panel(&mut self) -> (bool, TuiAction) {
        if self.live.save_in_flight {
            self.live.save_panel = None;
            return (true, TuiAction::None);
        }
        let Some(panel) = self.live.save_panel.take() else {
            return (false, TuiAction::None);
        };
        let Some(range) = panel.selected_range() else {
            return (true, TuiAction::None);
        };
        self.live.save_in_flight = true;
        self.live.save_alert = None;
        (true, TuiAction::Command(UiCommand::SaveLive { range }))
    }

    /// Handles mouse clicks, double-clicks, and wheel events on `Ctrl+S` save panel options.
    pub(crate) fn mouse_live_save(&mut self, input: MouseInput) -> (bool, TuiAction) {
        match input {
            MouseInput::Click {
                target: HitTarget::PickerRow(idx),
                ..
            } => {
                if let Some(ref mut panel) = self.live.save_panel {
                    (panel.select(idx), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            MouseInput::DoubleClick {
                target: HitTarget::PickerRow(idx),
                ..
            } => {
                if let Some(ref mut panel) = self.live.save_panel {
                    let _ = panel.select(idx);
                    self.confirm_save_panel()
                } else {
                    (false, TuiAction::None)
                }
            }
            MouseInput::Wheel {
                target: HitTarget::PickerRow(_),
                down,
            } => {
                if let Some(ref mut panel) = self.live.save_panel {
                    (panel.move_selection(down), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }

    /// Returns the muted top banner for the Live history pane, if any (`keep-plan` 3.3).
    #[must_use]
    pub(crate) fn history_top_banner(&self) -> Option<&'static str> {
        if self.live.rows.is_empty() {
            return None;
        }
        if self.live.history_loading_older && self.live.show_loading_banner {
            Some(HISTORY_LOADING_TEXT)
        } else if self.live.history_reached_start {
            Some(HISTORY_START_TEXT)
        } else {
            None
        }
    }

    /// Takes the one-shot startup [`UiCommand::LoadOlderHistory`] command queued after
    /// `HistoryLoaded` (`keep-plan` 9 K-1), with `before = min(now, first_live_row.at)`.
    pub fn take_startup_history_request(&mut self, now: Timestamp) -> Option<UiCommand> {
        if !self.live.startup_history_pending
            || self.live.startup_history_requested
            || self.live.history_load_disabled
            || self.live.history_loading_older
        {
            return None;
        }
        self.live.startup_history_pending = false;
        self.live.startup_history_requested = true;
        let before = self
            .live
            .row_meta
            .first()
            .map_or(now, |first| first.at.min(now));
        self.live.history_loading_older = true;
        self.live.show_loading_banner = false;
        Some(UiCommand::LoadOlderHistory {
            before,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
    }

    /// Returns a muted date divider (`"── Nov 28 ──"`) or same-day boundary divider
    /// (`"── Earlier ──"`) to draw before row `idx`, or `None` (`keep-plan` 3.3, 9 K-2).
    ///
    /// Dividers appear only when older history has been loaded (`is_older == true`). Across date
    /// changes a date divider is shown; at a same-day boundary between older history and the
    /// current run, `"── Earlier ──"` is shown instead. Current-run entries alone never get dividers.
    #[must_use]
    pub(crate) fn date_divider_before_row(&self, idx: usize) -> Option<String> {
        let meta = self.live.row_meta.get(idx)?;
        let has_older = self.live.row_meta.first().is_some_and(|m| m.is_older);
        if !has_older {
            return None;
        }
        let cur_date = local_ymd(meta.at, self.local_offset)?;
        if idx == 0 {
            let newest_date = local_ymd(self.live.row_meta.last()?.at, self.local_offset)?;
            if meta.is_older && cur_date != newest_date {
                return Some(format_date_divider_ymd(cur_date));
            }
            return None;
        }
        let prev = self.live.row_meta.get(idx - 1)?;
        if !prev.is_older && !meta.is_older {
            return None;
        }
        let prev_date = local_ymd(prev.at, self.local_offset)?;
        if cur_date != prev_date {
            Some(format_date_divider_ymd(cur_date))
        } else if prev.is_older && !meta.is_older {
            Some(HISTORY_EARLIER_DIVIDER.to_string())
        } else {
            None
        }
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

    /// Returns the current top scroll line offset of the split Summary sub-pane (`notesplit-plan` 3.4).
    #[must_use]
    pub fn summary_scroll_top(&self) -> usize {
        self.live.summary_scroll_top
    }

    /// Applies one [`UiUpdate`] to the live screen state.
    pub fn apply_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::HistoryLoaded(entries) => self.apply_history_loaded(entries),
            UiUpdate::EntryUpsert(entry) => self.apply_entry_upsert(entry),
            UiUpdate::Reply(reply_state) => self.apply_reply(&reply_state),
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
            UiUpdate::Notes(view) => self.apply_notes_update(view),
            UiUpdate::NotesExport(export) => {
                self.live.notes_export = export;
            }
            UiUpdate::NotesReview { id, state } => {
                if self.live.notes_view.id.as_ref() == Some(&id) {
                    let was_showing_prev = self.is_showing_previous_note();
                    self.live.notes_view.review = state;
                    if self.has_notes_content() {
                        self.live.previous_note = None;
                    }
                    if was_showing_prev && !self.is_showing_previous_note() {
                        self.live.notes_follow = true;
                        self.live.notes_scroll_top = 0;
                        self.live.summary_scroll_top = 0;
                        self.live.selection.clear_if_pane(SelectablePane::Notes);
                        self.live.selection.clear_if_pane(SelectablePane::Summary);
                    }
                    self.normalize_summary_focus_after_update();
                }
            }
            UiUpdate::ReviewStatus(status) => {
                self.live.review_status = status;
            }
            UiUpdate::Compose { id, state } => {
                let _ = self.live.say.apply_compose(id, state);
            }
            UiUpdate::HistoryOlder {
                entries,
                reached_start,
            } => self.apply_history_older(entries, reached_start),
            UiUpdate::PreviousNote(view) => {
                if !self.live.previous_note_dismissed
                    && !self.has_notes_content()
                    && (!view.keynotes.is_empty() || !matches!(view.summary, SummaryState::Idle))
                {
                    self.live.previous_note = Some(view);
                    self.live.summary_scroll_top = 0;
                    self.live.annot_version = self.live.annot_version.wrapping_add(1);
                }
            }
            UiUpdate::SaveResult(outcome) => {
                self.live.save_in_flight = false;
                let (text, is_error) = format_save_outcome(&outcome);
                self.live.save_alert = Some(AlertLine {
                    text,
                    is_error,
                    is_raw: false,
                });
            }
            UiUpdate::RangeSummary(view) => {
                self.range_summary = Some(view);
            }
            UiUpdate::Annotations(items) => {
                for item in items {
                    let dup = self.live.loaded_annotations.iter().any(|existing| {
                        existing.at == item.at
                            && existing.kind == item.kind
                            && existing.text == item.text
                    });
                    if !dup {
                        self.live.loaded_annotations.push(item);
                    }
                }
                self.live.annot_version = self.live.annot_version.wrapping_add(1);
            }
            UiUpdate::Speakers(speakers) => self.apply_speakers(speakers),
        }
    }

    fn apply_history_loaded(&mut self, entries: Vec<LogEntry>) {
        for entry in &entries {
            self.live.max_seen_id = Some(match self.live.max_seen_id {
                Some(prev) => prev.max(entry.id),
                None => entry.id,
            });
        }
        let start = self.live.history_index.load(&entries);
        let mut rows = Vec::with_capacity(entries.len().saturating_sub(start));
        let mut row_meta = Vec::with_capacity(entries.len().saturating_sub(start));
        let mut seen: HashMap<SentenceId, usize> = HashMap::new();
        for entry in &entries[start..] {
            let row = format_entry(entry, self.local_offset);
            let meta = RowMeta {
                id: entry.id,
                at: entry.at,
                state: entry.state,
                is_older: false,
            };
            if let Some(&pos) = seen.get(&entry.id) {
                rows[pos] = row;
                row_meta[pos] = meta;
            } else {
                seen.insert(entry.id, rows.len());
                rows.push(row);
                row_meta.push(meta);
            }
        }
        self.live.rows = rows;
        self.live.row_meta = row_meta;
        self.live.rows_version = self.live.rows_version.wrapping_add(1);
        self.live
            .selection
            .clear_if_pane(SelectablePane::Translation);
        self.live.timeline_range = None;
        self.live.timeline_drag = None;
        if self.live.live_floor > SentenceId(0) {
            self.retain_rows_from_floor();
        }
        self.live.follow = true;
        self.live.pending_evicted_rows = 0;
        self.live.history_loading_older = false;
        self.live.show_loading_banner = false;
        self.live.history_reached_start = false;
        self.live.pending_scroll_anchor = None;
        self.live.row_line_starts.clear();
        if !self.live.startup_history_requested && !self.live.history_load_disabled {
            self.live.startup_history_pending = true;
        }
    }

    fn apply_entry_upsert(&mut self, entry: LogEntry) {
        self.live.max_seen_id = Some(match self.live.max_seen_id {
            Some(prev) => prev.max(entry.id),
            None => entry.id,
        });
        if entry.id < self.live.live_floor {
            return;
        }
        let row = format_entry(&entry, self.local_offset);
        let meta = RowMeta {
            id: entry.id,
            at: entry.at,
            state: entry.state,
            is_older: false,
        };
        match self.live.history_index.upsert(entry.id) {
            UpsertAction::Replaced { index } => {
                if index < self.live.rows.len() {
                    self.live.rows[index] = row;
                    self.live.row_meta[index] = meta;
                    self.live.rows_version = self.live.rows_version.wrapping_add(1);
                }
            }
            UpsertAction::Appended { evicted } => {
                if evicted > 0 {
                    let drop_n = evicted.min(self.live.rows.len());
                    self.live.rows.drain(0..drop_n);
                    self.live.row_meta.drain(0..drop_n);
                    self.live.selection.on_translation_rows_evicted(drop_n);
                    self.live.history_reached_start = false;
                    if let Some((anchor_row, anchor_offset)) = self.live.pending_scroll_anchor {
                        self.live.pending_scroll_anchor =
                            Some((anchor_row.saturating_sub(drop_n), anchor_offset));
                    } else if !self.live.follow {
                        self.live.pending_evicted_rows =
                            self.live.pending_evicted_rows.saturating_add(drop_n);
                    }
                }
                self.live.rows.push(row);
                self.live.row_meta.push(meta);
                self.live.rows_version = self.live.rows_version.wrapping_add(1);
            }
        }
    }

    fn apply_history_older(&mut self, entries: Vec<LogEntry>, reached_start: bool) {
        self.live.history_loading_older = false;
        self.live.show_loading_banner = false;
        if self.live.history_load_disabled {
            return;
        }
        let was_empty = self.live.rows.is_empty();
        let anchor = self.capture_scroll_anchor();
        let kept = self.live.history_index.prepend_older(entries.len());
        let capped = kept < entries.len();
        self.live.history_reached_start = reached_start && !capped;

        if kept == 0 {
            return;
        }

        let slice = &entries[entries.len().saturating_sub(kept)..];
        let mut new_rows = Vec::with_capacity(kept);
        let mut new_meta = Vec::with_capacity(kept);
        for entry in slice {
            new_rows.push(format_entry(entry, self.local_offset));
            new_meta.push(RowMeta {
                id: entry.id,
                at: entry.at,
                state: entry.state,
                is_older: true,
            });
        }
        self.live.selection.capture_translation_prepend_anchor(kept);
        self.live.rows.splice(0..0, new_rows);
        self.live.row_meta.splice(0..0, new_meta);
        self.live.rows_version = self.live.rows_version.wrapping_add(1);
        self.live.row_line_starts.clear();
        if !was_empty {
            self.live.pending_scroll_anchor = Some((anchor.0.saturating_add(kept), anchor.1));
        }
    }

    fn capture_scroll_anchor(&self) -> (usize, usize) {
        if let Some(pending) = self.live.pending_scroll_anchor {
            return pending;
        }
        if self.live.row_line_starts.len() != self.live.rows.len()
            || self.live.row_line_starts.is_empty()
        {
            return (0, 0);
        }
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let cur_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };
        let idx = self
            .live
            .row_line_starts
            .partition_point(|&start| start <= cur_top);
        if idx == 0 {
            (0, 0)
        } else {
            let row = idx - 1;
            let offset = cur_top.saturating_sub(self.live.row_line_starts[row]);
            (row, offset)
        }
    }

    fn normalize_summary_focus_after_update(&mut self) {
        if !self.has_visible_summary() {
            self.live.summary_scroll_top = 0;
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            if self.live.live_focus == LiveFocus::Summary {
                self.live.live_focus = if self.is_notes_pane_visible() {
                    LiveFocus::Notes
                } else {
                    LiveFocus::Translation
                };
            }
        }
    }

    fn apply_notes_update(&mut self, mut view: NotesView) {
        self.live.annot_version = self.live.annot_version.wrapping_add(1);
        let was_showing_prev = self.is_showing_previous_note();
        let prev_done_at = match self.live.notes_view.summary {
            SummaryState::Done { at, .. } => Some(at),
            _ => None,
        };
        let was_generating = matches!(
            self.live.notes_view.summary,
            SummaryState::Generating { .. }
        );
        let was_failed = matches!(self.live.notes_view.summary, SummaryState::Failed { .. });

        let new_done_at = match view.summary {
            SummaryState::Done { at, .. } => Some(at),
            _ => None,
        };
        let now_generating = matches!(view.summary, SummaryState::Generating { .. });
        let now_failed = matches!(view.summary, SummaryState::Failed { .. });

        if view.id != self.live.notes_view.id {
            self.live.notes_follow = true;
            self.live.notes_scroll_top = 0;
            self.live.summary_scroll_top = 0;
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
            if view.id.is_none() {
                self.live.notes_export = ExportState::Local;
            }
            self.live.last_pipeline_review = view.review.clone();
        } else {
            if view.keynotes != self.live.notes_view.keynotes {
                self.live.pending_note_delete = None;
            }
            if (new_done_at.is_some() && new_done_at != prev_done_at)
                || (now_generating && !was_generating)
                || (now_failed && !was_failed)
            {
                self.live.summary_scroll_top = 0;
            }
            if view.review != self.live.last_pipeline_review {
                self.live.last_pipeline_review = view.review.clone();
            } else {
                // Preserve any asynchronous NotesReview state pushed by NotesService
                // when pipeline refreshes lines/keynotes without changing review state.
                view.review = self.live.notes_view.review.clone();
            }
        }
        self.live.notes_view = view;
        if self.has_notes_content() {
            self.live.previous_note = None;
        }
        if was_showing_prev && !self.is_showing_previous_note() {
            self.live.notes_follow = true;
            self.live.notes_scroll_top = 0;
            self.live.summary_scroll_top = 0;
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
        }
        self.normalize_note_item_selection();
        self.normalize_summary_focus_after_update();
    }

    fn apply_reply(&mut self, state: &ReplyState) {
        self.live.coach_error = None;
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

    /// Clears cached Live scrollbar rectangles at the start of each frame before panes register
    /// active scrollbars (`sbdrag-plan` SB-1).
    pub(crate) fn clear_live_scrollbar_rects(&mut self) {
        self.live.sb_translation = None;
        self.live.sb_keynotes = None;
        self.live.sb_summary = None;
        self.live.sb_say = None;
        self.live.timeline_bar_layout = None;
    }

    /// Clears any selected time range on the bottom Live timeline bar (`timeline-plan` T-6).
    /// Returns `true` if a range was cleared.
    pub fn clear_timeline_range(&mut self) -> bool {
        let had_range = self.live.timeline_range.take().is_some();
        let had_drag = self.live.timeline_drag.take().is_some();
        had_range || had_drag
    }

    /// Closes the timeline annotation popover if open (`annot-plan` H-3, H-4).
    /// Returns `true` if a popover was closed.
    pub fn close_timeline_popover(&mut self) -> bool {
        self.live.timeline_popover.take().is_some()
    }

    /// Returns `true` when the timeline annotation popover is currently open (hover or pinned).
    #[must_use]
    pub const fn is_timeline_popover_open(&self) -> bool {
        self.live.timeline_popover.is_some()
    }

    /// Returns `true` when the timeline annotation popover is click-pinned open (H-4).
    #[must_use]
    pub const fn is_timeline_popover_pinned(&self) -> bool {
        matches!(self.live.timeline_popover, Some(p) if p.pinned)
    }

    /// Returns a one-shot [`UiCommand::LoadAnnotations`] whenever the loaded timeline range
    /// expands toward an earlier start timestamp (`annot-plan` H-1).
    ///
    /// Repeated calls for the same (or narrower) timeline range return `None`.
    pub fn take_annotations_request(&mut self) -> Option<UiCommand> {
        let first = self.live.row_meta.first()?.at;
        let last = self.live.row_meta.last()?.at;
        if self
            .live
            .annot_requested_from
            .is_none_or(|prev_from| first < prev_from)
        {
            self.live.annot_requested_from = Some(first);
            Some(UiCommand::LoadAnnotations {
                from: first,
                to: last,
            })
        } else {
            None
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

        if let Some((anchor_row, anchor_offset)) = self.live.pending_scroll_anchor.take() {
            if let Some(&row_start) = self.live.row_line_starts.get(anchor_row) {
                let target = row_start.saturating_add(anchor_offset);
                self.live.scroll_top = target.min(max_scroll);
                if self.live.scroll_top < max_scroll {
                    self.live.follow = false;
                }
            }
            self.live.pending_evicted_rows = 0;
        } else if self.live.pending_evicted_rows > 0 {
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

    /// Updates split Summary sub-pane scroll geometry computed by the renderer and returns the
    /// clamped `summary_scroll_top` offset (`notesplit-plan` 3.4).
    pub(crate) fn sync_summary_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.live.summary_total_lines = total_lines;
        self.live.summary_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if self.live.summary_scroll_top > max_scroll {
            self.live.summary_scroll_top = max_scroll;
        }
        self.live.summary_scroll_top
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
            if !self.live.row_meta[idx].is_older
                && self.live.row_meta[idx].state == EntryState::Open
            {
                trailing_open_start = Some(idx);
            } else {
                break;
            }
        }

        let keep_from = match trailing_open_start {
            Some(idx) => self.live.row_meta[idx].id,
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
        self.live.history_load_disabled = true;
        self.live.startup_history_pending = false;
        self.live.history_loading_older = false;
        self.live.show_loading_banner = false;
        self.live.history_reached_start = false;
        self.live.pending_scroll_anchor = None;
        self.live.row_line_starts.clear();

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
        self.live.coach_panel = None;
        self.live.coach_error = None;
        self.live.save_panel = None;
        self.live.save_alert = None;
        self.live.memo_input = None;
        self.live.memo_cursor_pos = None;
        self.live.selected_note_item = None;
        self.live.pending_note_delete = None;
        self.live
            .selection
            .clear_if_pane(SelectablePane::Translation);
        self.live.timeline_range = None;
        self.live.timeline_drag = None;
        self.live.timeline_popover = None;
        self.live.loaded_annotations.clear();
        self.live.annot_requested_from = None;
        self.live.annot_version = self.live.annot_version.wrapping_add(1);

        // CP-1: Ctrl+L also clears any displayed previous note and prevents it from returning
        // during the rest of this run, applying the same scroll/selection/focus cleanup rule.
        let was_showing_prev = self.is_showing_previous_note();
        self.live.previous_note = None;
        self.live.previous_note_dismissed = true;
        if was_showing_prev {
            self.live.notes_follow = true;
            self.live.notes_scroll_top = 0;
            self.live.summary_scroll_top = 0;
            self.live.selection.clear_if_pane(SelectablePane::Notes);
            self.live.selection.clear_if_pane(SelectablePane::Summary);
        }
        self.normalize_summary_focus_after_update();

        self.live.live_floor
    }

    fn retain_rows_from_floor(&mut self) {
        self.live.history_index.retain_from(self.live.live_floor);
        let mut next_rows = Vec::with_capacity(self.live.rows.len());
        let mut next_meta = Vec::with_capacity(self.live.row_meta.len());
        for (row, meta) in self.live.rows.drain(..).zip(self.live.row_meta.drain(..)) {
            if !meta.is_older && meta.id >= self.live.live_floor {
                next_rows.push(row);
                next_meta.push(meta);
            }
        }
        self.live.rows = next_rows;
        self.live.row_meta = next_meta;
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

    /// Scrolls the split Summary sub-pane to the top (`Home`, `notesplit-plan` 3.4).
    pub fn summary_scroll_home(&mut self) -> bool {
        let max_scroll = self
            .live
            .summary_total_lines
            .saturating_sub(self.live.summary_viewport_height);
        let prev_top = self.live.summary_scroll_top.min(max_scroll);
        self.live.summary_scroll_top = 0;
        prev_top != 0
    }

    /// Scrolls the split Summary sub-pane to the bottom (`End`, `notesplit-plan` 3.4).
    pub fn summary_scroll_end(&mut self) -> bool {
        let max_scroll = self
            .live
            .summary_total_lines
            .saturating_sub(self.live.summary_viewport_height);
        let prev_top = self.live.summary_scroll_top.min(max_scroll);
        self.live.summary_scroll_top = max_scroll;
        prev_top != max_scroll
    }

    /// Scrolls the split Summary sub-pane upward by `delta` rows (`notesplit-plan` 3.4).
    pub fn summary_scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .summary_total_lines
            .saturating_sub(self.live.summary_viewport_height);
        let prev_top = self.live.summary_scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_sub(delta);
        self.live.summary_scroll_top = next_top;
        next_top != prev_top
    }

    /// Scrolls the split Summary sub-pane downward by `delta` rows (`notesplit-plan` 3.4).
    pub fn summary_scroll_down(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .summary_total_lines
            .saturating_sub(self.live.summary_viewport_height);
        let prev_top = self.live.summary_scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.live.summary_scroll_top = next_top;
        next_top != prev_top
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

    /// Scrolls the Live translation pane upward by `delta` lines; when already at the top,
    /// triggers [`UiCommand::LoadOlderHistory`] if older history may exist (`keep-plan` 3.3).
    pub(crate) fn scroll_up_live(&mut self, delta: usize) -> (bool, TuiAction) {
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let prev_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };
        if prev_top == 0 && delta > 0 {
            if let Some(cmd) = self.maybe_request_older_history() {
                return (true, TuiAction::Command(cmd));
            }
            return (false, TuiAction::None);
        }
        (self.scroll_up(delta), TuiAction::None)
    }

    fn maybe_request_older_history(&mut self) -> Option<UiCommand> {
        if self.live.history_load_disabled
            || self.live.history_loading_older
            || self.live.history_reached_start
            || self.live.rows.len() >= MAX_HISTORY_ENTRIES
        {
            return None;
        }
        let before = self.live.row_meta.first()?.at;
        self.live.history_loading_older = true;
        self.live.show_loading_banner = true;
        Some(UiCommand::LoadOlderHistory {
            before,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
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

    /// Returns the currently displayed note (`previous_note` when shown, otherwise `notes_view`).
    #[must_use]
    pub(crate) fn displayed_notes(&self) -> &NotesView {
        if self.is_showing_previous_note() {
            self.live
                .previous_note
                .as_ref()
                .unwrap_or(&self.live.notes_view)
        } else {
            &self.live.notes_view
        }
    }

    /// Returns `true` when the inline memo add/edit input line is open (`annot-plan` A-1, D-3).
    #[must_use]
    pub fn is_memo_input_open(&self) -> bool {
        self.live.memo_input.is_some()
    }

    /// Returns `true` when the inline memo input is editing an existing note item (`e`, D-3).
    #[must_use]
    pub fn is_memo_input_editing(&self) -> bool {
        self.live
            .memo_input
            .as_ref()
            .is_some_and(MemoInputState::is_edit)
    }

    /// Returns the current text in the open inline memo input, if open.
    #[must_use]
    pub fn memo_input(&self) -> Option<&str> {
        self.live.memo_input.as_ref().map(|m| m.input.as_str())
    }

    /// Returns the anchor timestamp of the open inline memo input, if open.
    #[must_use]
    pub fn memo_input_at(&self) -> Option<Timestamp> {
        self.live.memo_input.as_ref().map(|m| m.at)
    }

    /// Returns the editing cursor byte offset inside [`Self::memo_input`], if open.
    #[must_use]
    pub fn memo_cursor_byte(&self) -> Option<usize> {
        self.live.memo_input.as_ref().map(|m| m.cursor_byte)
    }

    /// Returns the terminal `(x, y)` cursor position set during the last render while the memo
    /// input line is open.
    #[must_use]
    pub fn memo_cursor_position(&self) -> Option<(u16, u16)> {
        self.live.memo_cursor_pos
    }

    /// Clears the cached memo input cursor position (called before each frame draw).
    pub(crate) fn clear_memo_cursor_position(&mut self) {
        self.live.memo_cursor_pos = None;
    }

    /// Returns the active terminal cursor position for the Live tab (memo input takes priority over Say).
    #[must_use]
    pub(crate) fn active_live_cursor_position(&self) -> Option<(u16, u16)> {
        self.live.memo_cursor_pos.or(self.live.say.cursor_pos)
    }

    /// Returns the index of the picked keynote/memo item in the Notes pane, if any (`annot-plan` D-1).
    #[must_use]
    pub fn selected_note_item(&self) -> Option<usize> {
        self.live.selected_note_item
    }

    /// Returns the index of the note item currently awaiting `Delete? Enter / Esc` confirmation (D-2).
    #[must_use]
    pub fn pending_note_delete(&self) -> Option<usize> {
        self.live.pending_note_delete
    }

    /// Opens the inline memo input line for a new memo (`m`, A-1).
    pub(crate) fn open_memo_input(&mut self) -> bool {
        let at = self
            .selection_time_range()
            .map(|(from, _)| from)
            .or_else(|| self.live.row_meta.last().map(|m| m.at))
            .unwrap_or_else(Timestamp::now_utc);
        if self.notice_text == PIN_EMPTY_NOTICE {
            self.notice_text.clear();
        }
        self.live.pending_note_delete = None;
        self.live.memo_input = Some(MemoInputState::new_add(at));
        true
    }

    /// Opens the inline memo input pre-filled with the picked memo or pinned item's text (`e`, D-3).
    /// Returns `false` when nothing is picked, the note has no ID, or the picked item is `Auto`.
    pub(crate) fn open_memo_edit_for_selected(&mut self) -> bool {
        let Some(idx) = self.live.selected_note_item else {
            return false;
        };
        let (note_id, at, text) = {
            let notes = self.displayed_notes();
            let Some(note_id) = notes.id.clone() else {
                return false;
            };
            let Some(item) = notes.keynotes.get(idx) else {
                return false;
            };
            if item.kind == KeynoteKind::Auto {
                return false;
            }
            (note_id, item.at, item.text.clone())
        };
        self.live.pending_note_delete = None;
        self.live.memo_input = Some(MemoInputState::new_edit(note_id, at, text));
        true
    }

    /// Inserts a plain character into the open memo input line (`KeyContext::LiveMemo`).
    pub(crate) fn handle_memo_char(&mut self, ch: char) -> (bool, TuiAction) {
        if let Some(memo) = self.live.active_input_mut() {
            (memo.insert_char(ch), TuiAction::None)
        } else {
            (false, TuiAction::None)
        }
    }

    /// Cancels and closes the open memo input line (`Esc`, A-1).
    pub(crate) fn cancel_memo_input(&mut self) -> bool {
        self.live.memo_cursor_pos = None;
        let popup = self.live.speaker_popup.take().is_some();
        self.live.memo_input.take().is_some() || popup
    }

    /// Submits the open memo input (`Enter`, A-1 / D-3), closing it and emitting `AddMemo` or
    /// `EditNoteItem`. Does nothing if the trimmed input is empty.
    pub(crate) fn submit_memo_input(&mut self) -> (bool, TuiAction) {
        let Some(submit) = self
            .live
            .memo_input
            .as_ref()
            .and_then(MemoInputState::build_submit_command)
        else {
            return (false, TuiAction::None);
        };
        self.live.memo_input = None;
        self.live.memo_cursor_pos = None;
        let Some(cmd) = submit else {
            return (true, TuiAction::None);
        };
        if let UiCommand::EditNoteItem {
            ref note,
            at,
            ref old_text,
            ref new_text,
        } = cmd
        {
            if self.is_showing_previous_note() {
                if let Some(ref mut prev) = self.live.previous_note {
                    if prev.id.as_ref() == Some(note) {
                        if let Some(item) = prev
                            .keynotes
                            .iter_mut()
                            .find(|k| k.at == at && k.text == *old_text)
                        {
                            item.text = new_text.clone();
                        }
                    }
                }
            }
        }
        (true, TuiAction::Command(cmd))
    }

    /// Pins the active Translation-pane selection as a key point (`k`, A-2), or displays
    /// [`PIN_EMPTY_NOTICE`] when no Translation selection is active.
    pub(crate) fn trigger_pin_keynote(&mut self) -> (bool, TuiAction) {
        let Some(sel) = self.live.selection.selection else {
            self.notice_text = PIN_EMPTY_NOTICE.to_string();
            return (true, TuiAction::None);
        };
        if sel.pane != SelectablePane::Translation {
            self.notice_text = PIN_EMPTY_NOTICE.to_string();
            return (true, TuiAction::None);
        }
        let Some((from, _)) = self.selection_time_range() else {
            self.notice_text = PIN_EMPTY_NOTICE.to_string();
            return (true, TuiAction::None);
        };
        let raw = extract_selected_text(&self.live.selection.translation.lines, sel);
        let text = normalize_pin_text(&raw);
        if text.is_empty() {
            self.notice_text = PIN_EMPTY_NOTICE.to_string();
            return (true, TuiAction::None);
        }
        if self.notice_text == PIN_EMPTY_NOTICE {
            self.notice_text.clear();
        }
        self.clear_selection();
        (
            true,
            TuiAction::Command(UiCommand::PinKeynote { at: from, text }),
        )
    }

    /// Selects keynote/memo item `idx` in the Notes pane and focuses Notes (`annot-plan` D-1).
    pub(crate) fn select_note_item(&mut self, idx: usize) -> bool {
        let count = self.displayed_notes().keynotes.len();
        if idx >= count {
            return false;
        }
        let focused = self.set_live_focus(LiveFocus::Notes);
        let prev_sel = self.live.selected_note_item;
        let prev_del = self.live.pending_note_delete;
        self.live.selected_note_item = Some(idx);
        if self.live.pending_note_delete != Some(idx) {
            self.live.pending_note_delete = None;
        }
        focused
            || prev_sel != self.live.selected_note_item
            || prev_del != self.live.pending_note_delete
    }

    /// Clears any picked note item and pending delete confirmation (`Esc`, D-1).
    pub(crate) fn clear_note_item_selection(&mut self) -> bool {
        let had_sel = self.live.selected_note_item.take().is_some();
        let had_del = self.live.pending_note_delete.take().is_some();
        had_sel || had_del
    }

    /// Moves the picked note item up (`down == false`) or down (`down == true`), keeping it
    /// scrolled into view (`annot-plan` D-1).
    pub(crate) fn move_selected_note_item(&mut self, down: bool) -> bool {
        let count = self.displayed_notes().keynotes.len();
        if count == 0 {
            return self.clear_note_item_selection();
        }
        let Some(cur) = self.live.selected_note_item else {
            return false;
        };
        let cur = cur.min(count - 1);
        let next = if down {
            cur.saturating_add(1).min(count - 1)
        } else {
            cur.saturating_sub(1)
        };
        let cleared_del = self.live.pending_note_delete.take().is_some();
        let moved = next != cur;
        self.live.selected_note_item = Some(next);
        let scrolled = self.ensure_note_item_visible(next);
        moved || cleared_del || scrolled
    }

    fn ensure_note_item_visible(&mut self, idx: usize) -> bool {
        let Some(&(start, end)) = self.live.note_item_line_ranges.get(idx) else {
            return false;
        };
        let vp_h = self.live.notes_viewport_height;
        if vp_h == 0 || start >= end {
            return false;
        }
        let max_scroll = self.live.notes_total_lines.saturating_sub(vp_h);
        let cur_top = if self.live.notes_follow {
            max_scroll
        } else {
            self.live.notes_scroll_top.min(max_scroll)
        };
        let next_top = if start < cur_top {
            start
        } else if end > cur_top.saturating_add(vp_h) {
            end.saturating_sub(vp_h).min(max_scroll)
        } else {
            cur_top
        };
        let next_follow = next_top >= max_scroll;
        let changed = next_top != cur_top || self.live.notes_follow != next_follow;
        self.live.notes_scroll_top = next_top;
        self.live.notes_follow = next_follow;
        changed
    }

    /// Enters inline delete confirmation (`Delete? Enter / Esc`) for the picked note item (`Del`, D-2).
    pub(crate) fn request_delete_selected_note_item(&mut self) -> bool {
        let Some(idx) = self.live.selected_note_item else {
            return false;
        };
        let notes = self.displayed_notes();
        if notes.id.is_none() || idx >= notes.keynotes.len() {
            return false;
        }
        let changed = self.live.pending_note_delete != Some(idx);
        self.live.pending_note_delete = Some(idx);
        changed
    }

    /// Cancels an active inline delete confirmation without clearing the picked item (`Esc`, D-2).
    pub(crate) fn cancel_pending_note_delete(&mut self) -> bool {
        self.live.pending_note_delete.take().is_some()
    }

    /// Confirms deletion of the pending note item (`Enter`, D-2), emitting `UiCommand::RemoveNoteItem`.
    pub(crate) fn confirm_delete_selected_note_item(&mut self) -> (bool, TuiAction) {
        let Some(idx) = self.live.pending_note_delete.take() else {
            return (false, TuiAction::None);
        };
        let (note_id, at, text) = {
            let notes = self.displayed_notes();
            let Some(note_id) = notes.id.clone() else {
                return (true, TuiAction::None);
            };
            let Some(item) = notes.keynotes.get(idx) else {
                return (true, TuiAction::None);
            };
            (note_id, item.at, item.text.clone())
        };
        if self.is_showing_previous_note() {
            if let Some(ref mut prev) = self.live.previous_note {
                if idx < prev.keynotes.len() {
                    prev.keynotes.remove(idx);
                }
            }
            self.normalize_note_item_selection();
        }
        (
            true,
            TuiAction::Command(UiCommand::RemoveNoteItem {
                note: note_id,
                at,
                text,
            }),
        )
    }

    /// Clamps or clears `selected_note_item` and `pending_note_delete` after note content changes.
    pub(crate) fn normalize_note_item_selection(&mut self) {
        let count = self.displayed_notes().keynotes.len();
        if count == 0 {
            self.live.selected_note_item = None;
            self.live.pending_note_delete = None;
            return;
        }
        if let Some(idx) = self.live.selected_note_item {
            if idx >= count {
                self.live.selected_note_item = Some(count - 1);
            }
        }
        if let Some(idx) = self.live.pending_note_delete {
            if idx >= count || self.live.selected_note_item != Some(idx) {
                self.live.pending_note_delete = None;
            }
        }
    }
}
