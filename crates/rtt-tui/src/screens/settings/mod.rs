//! Settings popup state, dropdowns, sub-views, key handling, rendering, and mouse handling.

pub(crate) mod destination_picker;
pub(crate) mod dropdown;
pub(crate) mod key_input;
pub(crate) mod keys;
#[expect(
    clippy::large_enum_variant,
    reason = "Keep the public picker result by value after adding the reply backend to SettingsStatus"
)]
pub(crate) mod model_picker;
pub(crate) mod mouse;
pub(crate) mod render;
pub(crate) mod review_db_picker;
pub(crate) mod review_menu;
#[cfg(test)]
mod tests;

use std::time::Instant;

use ratatui::layout::Rect;
use rtt_core::{
    Destination, ModelInfo, ModelPurpose, NotesExport, Provider, ReviewDatabase, SttBackend,
};
use rtt_session_core::{SettingsCommand, SettingsTask, SettingsUpdate};

use crate::hit::ScrollTarget;
use crate::state::{ActiveTab, AlertLine, TuiState, SPINNER_TICK_INTERVAL, TRASH_CONFIRM_DURATION};

pub use destination_picker::{DestinationPickerAction, DestinationPickerState};
pub use dropdown::{
    compute_dropdown_rect, render_dropdown, DropdownHeader, DropdownItem, DropdownPlacement,
    DropdownView, SettingsDropdownAction, SettingsDropdownKind, SettingsDropdownState,
    DROPDOWN_MAX_VISIBLE_ROWS,
};
pub use key_input::{
    render_key_input_rows, KeyInputAction, KeyInputFocus, KeyInputState, SonioxKeyInputState,
};
pub use model_picker::{
    format_model_price, format_probe_seconds, ModelPickerAction, ModelPickerState,
    ModelPickerUpdateResult,
};
pub use render::compute_settings_popup_rect;
pub use review_db_picker::{ReviewDbPickerAction, ReviewDbPickerState};
pub use review_menu::{ReviewMenuAction, ReviewMenuItem, ReviewMenuState};

/// All providers selectable with `←`/`→` in the key input provider picker (`onboard-plan` U-2).
pub const ALL_PROVIDERS: [Provider; 7] = [
    Provider::OpenAi,
    Provider::Gemini,
    Provider::Anthropic,
    Provider::OpenRouter,
    Provider::Groq,
    Provider::Nvidia,
    Provider::Custom,
];

/// Hint shown in muted style when non-ASCII characters are entered or pasted into the API key field.
pub const NON_ASCII_KEY_HINT: &str = "Switch the keyboard to English input and paste again.";

/// Confirmation prompt shown after pressing `Delete` once on the API key row in Settings (U-4).
pub const KEY_REMOVE_CONFIRM_TEXT: &str = "Press Delete again to remove the saved key.";

/// Option label for using the translation model for notes (`notes-plan` N-C10, N-U5).
pub const SAME_AS_TRANSLATION_LABEL: &str = "Same as translation";

/// Settings Review menu action label for immediate background sync (`review-plan` RV-9, R-10).
pub const REVIEW_CHECK_NOW_LABEL: &str = "Check now";

/// Explanation shown under the Notion review database picker when any database lacks the required
/// `Status` property values (`review-plan` RV-10, R-19).
pub const REVIEW_DB_INVALID_REASON: &str =
    "Needs a Status property with Pending, Approved, Rejected, Merged";

/// Formats the value displayed on the Settings `Review` row (`review-plan` R-19).
#[must_use]
pub fn format_review_setting_value(notes_review: bool, export: &NotesExport) -> String {
    if !notes_review {
        return "Off".to_string();
    }
    match export {
        NotesExport::Off => "On · local only".to_string(),
        NotesExport::Obsidian { folder, .. } => {
            let trimmed = folder.trim().trim_matches(|c| c == '/' || c == '\\');
            if trimmed.is_empty() {
                "On · Review".to_string()
            } else {
                format!("On · {trimmed}/Review")
            }
        }
        NotesExport::Notion {
            review_db,
            review_db_title,
            ..
        } => {
            if let Some(db_id) = review_db
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let title = review_db_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(db_id);
                format!("On · {title}")
            } else {
                "On · select database".to_string()
            }
        }
    }
}

/// Focusable row inside the Settings tab (`onboard-plan` U-4, `notes-plan` N-U5, `review-plan` R-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsRow {
    /// API provider (`Provider`).
    Provider,
    /// API key hint (`Key`).
    Key,
    /// Translation model (`Translation model`).
    TranslateModel,
    /// Reply suggestion model (`Reply model`).
    ReplyModel,
    /// API model or local agent session for replies.
    ReplyCoach,
    /// Live Captions recognition language (`Caption language`).
    CaptionLocale,
    /// Translation and reply-gloss language (`Translate to`).
    TargetLang,
    /// Microphone speech translation toggle (`Translate my speech`, `langfix-plan` LF-U3).
    TranslateMe,
    /// Speaker voice separation toggle saved for the next launch (`Speaker voices`, M3).
    SpeakerVoices,
    /// Caption engine saved for the next launch.
    CaptionEngine,
    /// Microphone handling, the same setting `F9` cycles (`Mic mode`).
    MicMode,
    /// Soniox API key hint (`Soniox key`).
    SonioxKey,
    /// Whether Soniox or the LLM provider translates Soniox captions (`Soniox translate`).
    SonioxTranslate,
    /// Automatic live keynotes toggle (`Live notes`, N-U5).
    NotesEnabled,
    /// Notes and summary model (`Notes model`, N-U5).
    NotesModel,
    /// Notes export destination (`Export to`, N-U5).
    NotesExport,
    /// Meeting brief review workflow (`Review`, R-19).
    NotesReview,
}

impl SettingsRow {
    /// All selectable rows in display order.
    pub const ALL: [SettingsRow; 17] = [
        Self::Provider,
        Self::Key,
        Self::TranslateModel,
        Self::ReplyModel,
        Self::ReplyCoach,
        Self::CaptionLocale,
        Self::TargetLang,
        Self::TranslateMe,
        Self::SpeakerVoices,
        Self::CaptionEngine,
        Self::MicMode,
        Self::SonioxKey,
        Self::SonioxTranslate,
        Self::NotesEnabled,
        Self::NotesModel,
        Self::NotesExport,
        Self::NotesReview,
    ];

    /// Moves to the next or previous row (clamped at top/bottom).
    #[must_use]
    pub fn step(self, delta: isize) -> Self {
        let idx = self.index();
        let next = if delta >= 0 {
            idx.saturating_add(delta as usize)
                .min(Self::ALL.len().saturating_sub(1))
        } else {
            idx.saturating_sub(delta.unsigned_abs())
        };
        Self::ALL[next]
    }

    /// Returns the zero-based display index of this row within [`Self::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&r| r == self).unwrap_or(0)
    }

    /// Returns the row at display index `index`, if within [`Self::ALL`].
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// Active inline editor inside the Settings tab.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsSubView {
    /// Top-level overview of API, language, notes, and version rows.
    Overview,
    /// U-2 API key input (opened by `Enter` on `Provider` or `Key`).
    KeyInput(KeyInputState),
    /// Soniox API key input (opened by `Enter` on `Soniox key`).
    SonioxKeyInput(SonioxKeyInputState),
    /// Waiting for `SettingsUpdate::Models` after `Enter` on a model row.
    LoadingModels {
        /// Purpose whose model list is being fetched.
        purpose: ModelPurpose,
    },
    /// U-3 model picker rendered as a dropdown under a model row (or full popup after a new key).
    ModelPicker(ModelPickerState),
    /// Shared dropdown selector for `Provider`, `Caption language`, `Translate to`, or `Live notes`
    /// (`setpop-plan` 3.3).
    Dropdown(SettingsDropdownState),
    /// Session selector shared with Live.
    CoachPicker(crate::CoachPickerState),
    /// Waiting for `SettingsUpdate::Destinations` after `Enter` on `Export to` (N-U5).
    LoadingDestinations,
    /// Selectable `Export to` destination list with muted non-selectable problems (N-U5).
    DestinationPicker(DestinationPickerState),
    /// Small `Review` action menu (`Check now` / `Off`, plus Notion database choice) (R-19).
    ReviewMenu(ReviewMenuState),
    /// Waiting for `SettingsUpdate::ReviewDatabases` (R-19).
    LoadingReviewDatabases {
        /// `true` when turning review from Off to On after picking a database.
        enable_after_select: bool,
    },
    /// Selectable Notion review database list with dimmed invalid entries and RV-10 note (R-19).
    ReviewDbPicker(ReviewDbPickerState),
}

/// Geometry captured during rendering for a Settings scrollbar (`sbdrag-plan` SB-1, SB-2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ScrollbarMetrics {
    pub(crate) rect: Rect,
    pub(crate) total: usize,
    pub(crate) viewport_h: usize,
}

/// State owned by [`crate::TuiState`] for the Settings tab (`onboard-plan` U-4, `notes-plan` N-U5/N-U6,
/// `review-plan` R-19).
#[derive(Debug, Clone)]
pub struct SettingsTabState {
    /// Currently selected top-level settings row.
    pub selected_row: SettingsRow,
    pub(crate) saved_engine: SttBackend,
    pub(crate) running_engine: SttBackend,
    engine_before_edit: Option<SttBackend>,
    /// Active sub-view (`Overview`, `KeyInput`, `LoadingModels`, `ModelPicker`, `LangEdit`,
    /// `LoadingDestinations`, `DestinationPicker`, `ReviewMenu`, `LoadingReviewDatabases`,
    /// or `ReviewDbPicker`).
    pub sub_view: SettingsSubView,
    /// Two-step `Delete` confirmation expiry on the `Key` or `Soniox key` row.
    pub pending_key_remove: Option<Instant>,
    /// Last successful probe result for the translation model (`(model_id, latency_ms)`).
    pub translate_probe: Option<(String, u64)>,
    /// Last successful probe result for the reply model (`(model_id, latency_ms)`).
    pub reply_probe: Option<(String, u64)>,
    /// Last successful probe result for a custom notes model (`(model_id, latency_ms)`).
    pub notes_probe: Option<(String, u64)>,
    /// Vertical scroll offset for the Overview rows on short viewports such as 52x16 (N-U6).
    pub overview_scroll_top: usize,
    /// Transient notice or error displayed on the Settings tab.
    pub alert: Option<AlertLine>,
    /// Follow-up flag set when selecting a Notion review database while turning review On (R-19).
    pub pending_enable_review: bool,
    pub(crate) overview_scroll_pinned: bool,
    pub(crate) overview_scrollbar: ScrollbarMetrics,
    pub(crate) list_scrollbar: ScrollbarMetrics,
    pub(crate) active_scrollbar_drag: Option<ScrollTarget>,
}

impl Default for SettingsTabState {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsTabState {
    /// Creates the default Settings tab state focused on the `Provider` row.
    #[must_use]
    pub fn new() -> Self {
        Self {
            selected_row: SettingsRow::Provider,
            saved_engine: SttBackend::default(),
            running_engine: SttBackend::default(),
            engine_before_edit: None,
            sub_view: SettingsSubView::Overview,
            pending_key_remove: None,
            translate_probe: None,
            reply_probe: None,
            notes_probe: None,
            overview_scroll_top: 0,
            alert: None,
            pending_enable_review: false,
            overview_scroll_pinned: false,
            overview_scrollbar: ScrollbarMetrics::default(),
            list_scrollbar: ScrollbarMetrics::default(),
            active_scrollbar_drag: None,
        }
    }

    /// Initializes the saved preference and the engine selected for this process.
    pub fn set_caption_engines(&mut self, saved: SttBackend, running: SttBackend) {
        self.saved_engine = saved;
        self.running_engine = running;
        self.engine_before_edit = None;
    }

    fn cycle_caption_engine(&mut self) {
        self.engine_before_edit.get_or_insert(self.saved_engine);
        self.saved_engine = self.saved_engine.next();
    }

    /// Returns the previous and selected preferences once, for saving or rolling back.
    pub fn take_caption_engine_save(&mut self) -> Option<(SttBackend, SttBackend)> {
        self.engine_before_edit
            .take()
            .map(|previous| (previous, self.saved_engine))
    }

    /// Returns `true` when an async operation (listing, probing, applying, destination lookup,
    /// or review database lookup) requires spinner ticks.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        match &self.sub_view {
            SettingsSubView::Overview
            | SettingsSubView::SonioxKeyInput(_)
            | SettingsSubView::Dropdown(_)
            | SettingsSubView::DestinationPicker(_)
            | SettingsSubView::ReviewMenu(_)
            | SettingsSubView::ReviewDbPicker(_) => false,
            SettingsSubView::KeyInput(input) => input.is_busy(),
            SettingsSubView::LoadingModels { .. }
            | SettingsSubView::LoadingDestinations
            | SettingsSubView::LoadingReviewDatabases { .. } => true,
            SettingsSubView::CoachPicker(picker) => picker.loading,
            SettingsSubView::ModelPicker(picker) => picker.is_busy(),
        }
    }

    /// Returns `true` when the active Settings sub-view accepts free-text character typing
    /// (either key input or the `ModelPicker` filter), so plain letters such as `q` type instead of quitting.
    #[must_use]
    pub fn is_text_input(&self) -> bool {
        matches!(
            self.sub_view,
            SettingsSubView::KeyInput(_)
                | SettingsSubView::SonioxKeyInput(_)
                | SettingsSubView::ModelPicker(_)
        ) || matches!(&self.sub_view, SettingsSubView::CoachPicker(p) if p.filtering)
    }

    /// Returns `true` when a floating dropdown or loading spinner box is open over the overview.
    #[must_use]
    pub fn is_dropdown_open(&self) -> bool {
        match &self.sub_view {
            SettingsSubView::CoachPicker(_)
            | SettingsSubView::Dropdown(_)
            | SettingsSubView::LoadingModels { .. }
            | SettingsSubView::LoadingDestinations
            | SettingsSubView::DestinationPicker(_)
            | SettingsSubView::ReviewMenu(_)
            | SettingsSubView::LoadingReviewDatabases { .. }
            | SettingsSubView::ReviewDbPicker(_) => true,
            SettingsSubView::ModelPicker(picker) => !picker.probe_both_then_apply(),
            SettingsSubView::Overview
            | SettingsSubView::KeyInput(_)
            | SettingsSubView::SonioxKeyInput(_) => false,
        }
    }

    /// Arms or confirms the two-step deletion timer of the selected key row (U-4). `has_key` tells
    /// whether that row has a key to remove.
    pub fn press_delete_key(
        &mut self,
        has_key: bool,
        now: Instant,
    ) -> (bool, Option<SettingsCommand>) {
        let remove = match self.selected_row {
            SettingsRow::Key if has_key => SettingsCommand::RemoveKey,
            SettingsRow::SonioxKey if has_key => SettingsCommand::RemoveSonioxKey,
            _ => return (false, None),
        };
        let confirmed = self.pending_key_remove.is_some_and(|expires| now < expires);
        if confirmed {
            self.pending_key_remove = None;
            self.alert = None;
            (true, Some(remove))
        } else {
            self.pending_key_remove = Some(now + TRASH_CONFIRM_DURATION);
            self.alert = None;
            (true, None)
        }
    }

    /// Expires pending two-step key deletion when `now` passes its deadline.
    pub fn expire_timers(&mut self, now: Instant) -> bool {
        if let Some(expires) = self.pending_key_remove {
            if now >= expires {
                self.pending_key_remove = None;
                return true;
            }
        }
        false
    }
}

impl TuiState {
    /// Applies one [`SettingsUpdate`] from [`rtt_session_core::SettingsBackend`] (U-2, U-3, U-4).
    ///
    /// Returns `(changed, follow_up_command)` where `follow_up_command` (e.g. second probe or
    /// `SettingsCommand::Apply`) should be dispatched back to the settings backend.
    pub fn apply_settings_update(
        &mut self,
        update: SettingsUpdate,
    ) -> (bool, Option<SettingsCommand>) {
        match update {
            SettingsUpdate::CliSessions(page) => (self.apply_page(page), None),
            SettingsUpdate::Failed {
                task: SettingsTask::ListingCliSessions,
                reason,
            } => (self.coach_failed(reason), None),
            SettingsUpdate::Failed {
                task: SettingsTask::SavingReplyBackend,
                reason,
            } if !self.settings_open => {
                self.live.coach_error = Some(AlertLine {
                    text: reason,
                    is_error: true,
                    is_raw: false,
                });
                (true, None)
            }
            SettingsUpdate::Status(status) => {
                let changed = !self.key_state_known || self.settings_status != status;
                self.settings_status = status;
                self.key_state_known = true;
                if self.settings.pending_enable_review {
                    self.settings.pending_enable_review = false;
                    if !self.settings_status.notes_review {
                        return (true, Some(SettingsCommand::SetReview(true)));
                    }
                }
                (changed, None)
            }
            SettingsUpdate::Applied(status) => {
                self.settings_status = status;
                self.key_state_known = true;
                self.settings.sub_view = SettingsSubView::Overview;
                self.settings.alert = None;
                self.settings.pending_key_remove = None;
                if !self.live.reply_generating {
                    self.next_spinner_tick = None;
                }
                (true, None)
            }
            SettingsUpdate::Busy(task) => {
                if let SettingsSubView::KeyInput(ref mut input) = self.settings.sub_view {
                    if task == SettingsTask::Listing {
                        input.set_busy(true);
                    }
                } else if let SettingsSubView::ModelPicker(ref mut picker) = self.settings.sub_view
                {
                    let _ = picker.apply_settings_update(&SettingsUpdate::Busy(task));
                }
                self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                (true, None)
            }
            SettingsUpdate::Models {
                pending,
                chat,
                speech,
                ..
            } => self.apply_settings_models(pending, chat, speech.len()),
            SettingsUpdate::Probed {
                purpose,
                model,
                latency_ms,
            } => self.apply_settings_probed(purpose, model, latency_ms),
            SettingsUpdate::Failed { task, reason } => self.apply_settings_failed(task, reason),
            SettingsUpdate::Destinations { items, problems } => {
                self.apply_settings_destinations(items, problems)
            }
            SettingsUpdate::ReviewDatabases { items, problems } => {
                self.apply_settings_review_dbs(items, problems)
            }
        }
    }

    fn apply_settings_models(
        &mut self,
        pending: bool,
        chat: Vec<ModelInfo>,
        speech_count: usize,
    ) -> (bool, Option<SettingsCommand>) {
        match self.settings.sub_view {
            SettingsSubView::KeyInput(_) => {
                let picker = ModelPickerState::new(
                    ModelPurpose::Translate,
                    pending,
                    chat,
                    speech_count,
                    None,
                );
                self.settings.sub_view = SettingsSubView::ModelPicker(picker);
                if !self.live.reply_generating {
                    self.next_spinner_tick = None;
                }
                (true, None)
            }
            SettingsSubView::LoadingModels { purpose } => {
                let initial = match purpose {
                    ModelPurpose::Translate => self.settings_status.translate_model.as_str(),
                    ModelPurpose::Reply => self.settings_status.reply_model.as_str(),
                    ModelPurpose::Notes => self.settings_status.notes_model.as_str(),
                };
                let picker =
                    ModelPickerState::new(purpose, false, chat, speech_count, Some(initial));
                self.settings.sub_view = SettingsSubView::ModelPicker(picker);
                if !self.live.reply_generating {
                    self.next_spinner_tick = None;
                }
                (true, None)
            }
            _ => (false, None),
        }
    }

    fn apply_settings_probed(
        &mut self,
        purpose: ModelPurpose,
        model: String,
        latency_ms: u64,
    ) -> (bool, Option<SettingsCommand>) {
        match purpose {
            ModelPurpose::Translate => {
                self.settings.translate_probe = Some((model.clone(), latency_ms));
            }
            ModelPurpose::Reply => {
                self.settings.reply_probe = Some((model.clone(), latency_ms));
            }
            ModelPurpose::Notes => {
                if model.is_empty() {
                    self.settings.notes_probe = None;
                } else {
                    self.settings.notes_probe = Some((model.clone(), latency_ms));
                }
            }
        }
        if let SettingsSubView::ModelPicker(ref mut picker) = self.settings.sub_view {
            let update_ref = SettingsUpdate::Probed {
                purpose,
                model,
                latency_ms,
            };
            let (changed, result) = picker.apply_settings_update(&update_ref);
            return match result {
                ModelPickerUpdateResult::None => (changed, None),
                ModelPickerUpdateResult::SendNext(cmd) => {
                    self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                    (true, Some(cmd))
                }
                ModelPickerUpdateResult::Applied(status) => {
                    self.settings_status = status;
                    self.key_state_known = true;
                    self.settings.sub_view = SettingsSubView::Overview;
                    (true, None)
                }
            };
        }
        (true, None)
    }

    fn apply_settings_failed(
        &mut self,
        task: SettingsTask,
        reason: String,
    ) -> (bool, Option<SettingsCommand>) {
        if !self.live.reply_generating {
            self.next_spinner_tick = None;
        }
        if task == SettingsTask::SavingNotes {
            self.settings.pending_enable_review = false;
        }
        match &mut self.settings.sub_view {
            SettingsSubView::KeyInput(input) if task == SettingsTask::Listing => {
                input.set_error(reason);
                (true, None)
            }
            SettingsSubView::LoadingModels { .. } if task == SettingsTask::Listing => {
                self.settings.sub_view = SettingsSubView::Overview;
                self.settings.alert = Some(AlertLine {
                    text: reason,
                    is_error: true,
                    is_raw: false,
                });
                (true, None)
            }
            SettingsSubView::LoadingDestinations if task == SettingsTask::ListingDestinations => {
                self.settings.sub_view = SettingsSubView::Overview;
                self.settings.alert = Some(AlertLine {
                    text: reason,
                    is_error: true,
                    is_raw: false,
                });
                (true, None)
            }
            SettingsSubView::LoadingReviewDatabases { .. }
                if task == SettingsTask::ListingReviewDatabases =>
            {
                self.settings.sub_view = SettingsSubView::Overview;
                self.settings.alert = Some(AlertLine {
                    text: reason,
                    is_error: true,
                    is_raw: false,
                });
                (true, None)
            }
            SettingsSubView::ModelPicker(picker)
                if matches!(task, SettingsTask::Probing(_) | SettingsTask::Applying) =>
            {
                let _ = picker.apply_settings_update(&SettingsUpdate::Failed { task, reason });
                (true, None)
            }
            _ => {
                self.settings.alert = Some(AlertLine {
                    text: reason,
                    is_error: true,
                    is_raw: false,
                });
                (true, None)
            }
        }
    }

    fn apply_settings_destinations(
        &mut self,
        items: Vec<Destination>,
        problems: Vec<String>,
    ) -> (bool, Option<SettingsCommand>) {
        if matches!(self.settings.sub_view, SettingsSubView::LoadingDestinations) {
            let picker =
                DestinationPickerState::new(items, problems, &self.settings_status.notes_export);
            self.settings.sub_view = SettingsSubView::DestinationPicker(picker);
            if !self.live.reply_generating {
                self.next_spinner_tick = None;
            }
            (true, None)
        } else {
            (false, None)
        }
    }

    fn apply_settings_review_dbs(
        &mut self,
        items: Vec<ReviewDatabase>,
        problems: Vec<String>,
    ) -> (bool, Option<SettingsCommand>) {
        if let SettingsSubView::LoadingReviewDatabases {
            enable_after_select,
        } = self.settings.sub_view
        {
            let current_db_id = match &self.settings_status.notes_export {
                NotesExport::Notion { review_db, .. } => review_db.as_deref(),
                _ => None,
            };
            let picker =
                ReviewDbPickerState::new(items, problems, current_db_id, enable_after_select);
            self.settings.sub_view = SettingsSubView::ReviewDbPicker(picker);
            if !self.live.reply_generating {
                self.next_spinner_tick = None;
            }
            (true, None)
        } else {
            (false, None)
        }
    }

    /// Handles a bracketed paste (`Event::Paste`) event for the active screen (U-2, U-3,
    /// `keep-plan` 3.5).
    ///
    /// On the Settings tab, forwards to the active API key input or model filter.
    /// On the Live tab (when no modal overlay is active and the Say pane is visible), focuses Say,
    /// clears any active text selection, and inserts the sanitized text into the Say input line.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        if self.settings_open {
            return match &mut self.settings.sub_view {
                SettingsSubView::KeyInput(input) => input.handle_paste(text),
                SettingsSubView::SonioxKeyInput(input) => input.handle_paste(text),
                SettingsSubView::ModelPicker(picker) => picker.handle_paste(text),
                SettingsSubView::CoachPicker(_) => self.handle_coach_paste(text),
                _ => false,
            };
        }
        if self.active_tab == ActiveTab::Live
            && self.live.lang_panel.is_none()
            && self.live.save_panel.is_none()
            && !text.is_empty()
        {
            if self.live.coach_panel.is_some() {
                return self.handle_coach_paste(text);
            }
            if let Some(memo) = self.live.active_input_mut() {
                return memo.paste(text);
            }
            if self.is_say_pane_visible() {
                let cleared = self.clear_selection();
                let focused = self.set_live_focus(crate::state::LiveFocus::Say);
                let pasted = self.live.say.paste(text);
                return cleared || focused || pasted;
            }
        }
        false
    }
}
