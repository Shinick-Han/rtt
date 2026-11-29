//! Live translation, notes pane, reply dock, and language panel screen.

pub(crate) mod keys;
pub(crate) mod lang_panel;
pub(crate) mod mouse;
pub(crate) mod notes;
pub(crate) mod render;
pub(crate) mod reply;
#[cfg(test)]
mod tests;

use std::time::Instant;

use rtt_core::{EntryState, ExportState, NotesView, ReviewState, ReviewStatus, SentenceId};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use rtt_uicommon::format::FormattedRow;
use rtt_uicommon::history::HistoryIndex;

use crate::state::{AlertLine, LangPanelState, LiveFocus, TuiState};

/// Live screen state (transcript rows, reply dock, scroll state, F10 language panel, notes pane).
#[derive(Debug)]
pub(crate) struct LiveScreen {
    pub(crate) lang_panel: Option<LangPanelState>,
    pub(crate) lang_panel_value_x: u16,
    pub(crate) history_index: HistoryIndex,
    pub(crate) rows: Vec<FormattedRow>,
    pub(crate) row_meta: Vec<(SentenceId, EntryState)>,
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
    pub(crate) live_focus: LiveFocus,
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
            live_focus: LiveFocus::Translation,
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
}
