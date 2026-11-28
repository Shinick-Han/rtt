//! Pure state machines and render helpers for API key input (U-2),
//! model list selection & probing (U-3), and the Settings tab (U-4) (`onboard-plan` 4.8).

use std::fmt;
use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::{
    CaptionLocale, Destination, Lang, ModelInfo, ModelPurpose, NotesExport, Price, Provider,
    ReviewDatabase, SecretText,
};
use rtt_session_core::{
    CaptionLocaleState, KeyOrigin, LanguageStatus, SettingsCommand, SettingsStatus, SettingsTask,
    SettingsUpdate,
};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::hit::{HitMap, HitTarget};
use crate::render::SCROLLBAR_THUMB_SYMBOL;
use crate::state::{AlertLine, LangPanelRow, TRASH_CONFIRM_DURATION};
use crate::theme::Theme;
use crate::wrap::{display_width, middle_truncate_path, truncate_to_width, wrap_text};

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

/// Currently focused input field inside [`KeyInputState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyInputFocus {
    /// Masked API key input line.
    Key,
    /// Provider selector (`← OpenAI →`).
    Provider,
    /// Custom API base URL input line (visible only when [`Provider::Custom`] is selected).
    BaseUrl,
}

/// Side effect returned by [`KeyInputState::handle_key`].
#[derive(Debug, Clone, PartialEq)]
pub enum KeyInputAction {
    /// No external command required.
    None,
    /// Send [`SettingsCommand::SubmitKey`] to the settings backend.
    Submit(SettingsCommand),
    /// User pressed `Esc` to cancel or skip key entry.
    Cancel,
}

/// Pure state for API key paste/typing, prefix provider detection, manual provider override,
/// and custom endpoint URL entry (`onboard-plan` U-2).
///
/// Hand-written [`fmt::Debug`] never prints the raw secret key.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyInputState {
    raw_key: String,
    detected_provider: Option<Provider>,
    selected_provider: Option<Provider>,
    provider_picker_open: bool,
    base_url: String,
    focus: KeyInputFocus,
    non_ascii_hint: bool,
    busy: bool,
    error: Option<String>,
}

impl fmt::Debug for KeyInputState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyInputState")
            .field("raw_key", &"[REDACTED]")
            .field("raw_key_len", &self.raw_key.chars().count())
            .field("detected_provider", &self.detected_provider)
            .field("selected_provider", &self.selected_provider)
            .field("provider_picker_open", &self.provider_picker_open)
            .field("base_url", &self.base_url)
            .field("focus", &self.focus)
            .field("non_ascii_hint", &self.non_ascii_hint)
            .field("busy", &self.busy)
            .field("error", &self.error)
            .finish()
    }
}

impl Default for KeyInputState {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyInputState {
    /// Creates an empty API key input state focused on the key line.
    #[must_use]
    pub fn new() -> Self {
        Self {
            raw_key: String::new(),
            detected_provider: None,
            selected_provider: None,
            provider_picker_open: false,
            base_url: String::new(),
            focus: KeyInputFocus::Key,
            non_ascii_hint: false,
            busy: false,
            error: None,
        }
    }

    /// Returns the number of characters currently in the key buffer.
    #[must_use]
    pub fn key_len(&self) -> usize {
        self.raw_key.chars().count()
    }

    /// Returns the currently focused field.
    #[must_use]
    pub fn focus(&self) -> KeyInputFocus {
        self.focus
    }

    /// Returns the prefix-detected provider, if any.
    #[must_use]
    pub fn detected_provider(&self) -> Option<Provider> {
        self.detected_provider
    }

    /// Returns the explicitly selected provider, or the auto-detected provider.
    #[must_use]
    pub fn effective_provider(&self) -> Option<Provider> {
        self.selected_provider.or(self.detected_provider)
    }

    /// Returns `true` when the `← provider →` selector row is visible.
    #[must_use]
    pub fn is_provider_picker_open(&self) -> bool {
        self.provider_picker_open
    }

    /// Returns the entered custom base URL (trimmed on submit).
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Returns `true` when the non-ASCII input hint should be displayed.
    #[must_use]
    pub fn non_ascii_hint(&self) -> bool {
        self.non_ascii_hint
    }

    /// Returns `true` while waiting for model listing (`SettingsTask::Listing`).
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Returns the latest error message from listing or local validation, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Marks the input as busy (`SettingsTask::Listing`).
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    /// Clears busy state and displays an error line.
    pub fn set_error(&mut self, reason: String) {
        self.busy = false;
        self.error = Some(reason);
    }

    /// Formats the masked key display: only `●` and (when length >= 8) `…` + last 4 chars (U-2).
    #[must_use]
    pub fn masked_key_display(&self) -> String {
        let chars: Vec<char> = self.raw_key.chars().collect();
        let len = chars.len();
        if len == 0 {
            return String::new();
        }
        if len < 8 {
            return "●".repeat(len);
        }
        let dots = (len - 4).min(12);
        let last4: String = chars[len - 4..].iter().collect();
        format!("{}…{last4}", "●".repeat(dots))
    }

    /// Handles a bracketed paste (`Event::Paste`) string, dropping non-ASCII and control chars.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        if self.busy {
            return false;
        }
        let mut saw_non_ascii = false;
        let mut accepted = String::new();
        for ch in text.chars() {
            if !ch.is_ascii() {
                saw_non_ascii = true;
            } else if !ch.is_ascii_control() {
                accepted.push(ch);
            }
        }

        let mut changed = false;
        if saw_non_ascii {
            if !self.non_ascii_hint {
                self.non_ascii_hint = true;
                changed = true;
            }
        } else if !accepted.is_empty() && self.non_ascii_hint {
            self.non_ascii_hint = false;
            changed = true;
        }

        if !accepted.is_empty() {
            self.error = None;
            if self.focus == KeyInputFocus::BaseUrl {
                self.base_url.push_str(&accepted);
            } else {
                self.focus = KeyInputFocus::Key;
                self.raw_key.push_str(&accepted);
                self.detected_provider = Provider::detect(&self.raw_key);
            }
            changed = true;
        }
        changed
    }

    /// Handles one key press inside the API key input UI (U-2).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, KeyInputAction) {
        let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            self.busy = false;
            return (true, KeyInputAction::Cancel);
        }

        if self.busy {
            return (false, KeyInputAction::None);
        }

        // Ctrl+U clears the active input field (U-2).
        if ctrl_only && matches!(key.code, KeyCode::Char('u' | 'U')) {
            if self.focus == KeyInputFocus::BaseUrl {
                let changed = !self.base_url.is_empty() || self.error.is_some();
                self.base_url.clear();
                self.error = None;
                return (changed, KeyInputAction::None);
            }
            let changed = !self.raw_key.is_empty()
                || self.selected_provider.is_some()
                || self.provider_picker_open
                || self.non_ascii_hint
                || self.error.is_some();
            self.raw_key.clear();
            self.detected_provider = None;
            self.selected_provider = None;
            self.provider_picker_open = false;
            self.base_url.clear();
            self.focus = KeyInputFocus::Key;
            self.non_ascii_hint = false;
            self.error = None;
            return (changed, KeyInputAction::None);
        }

        match key.code {
            KeyCode::Backspace if no_ctrl_alt => {
                if self.focus == KeyInputFocus::BaseUrl {
                    let popped = self.base_url.pop().is_some();
                    if popped {
                        self.error = None;
                    }
                    return (popped, KeyInputAction::None);
                }
                self.focus = KeyInputFocus::Key;
                let popped = self.raw_key.pop().is_some();
                if popped {
                    self.detected_provider = Provider::detect(&self.raw_key);
                    self.error = None;
                    if self.raw_key.is_empty() {
                        self.selected_provider = None;
                        self.provider_picker_open = false;
                    }
                }
                (popped, KeyInputAction::None)
            }
            KeyCode::Left if no_ctrl_alt && self.focus != KeyInputFocus::BaseUrl => {
                self.cycle_provider(false);
                (true, KeyInputAction::None)
            }
            KeyCode::Right if no_ctrl_alt && self.focus != KeyInputFocus::BaseUrl => {
                self.cycle_provider(true);
                (true, KeyInputAction::None)
            }
            KeyCode::Down if no_ctrl_alt => {
                let prev = self.focus;
                if self.focus == KeyInputFocus::Key && self.provider_picker_open {
                    self.focus = KeyInputFocus::Provider;
                } else if matches!(self.focus, KeyInputFocus::Key | KeyInputFocus::Provider)
                    && self.effective_provider() == Some(Provider::Custom)
                {
                    self.focus = KeyInputFocus::BaseUrl;
                }
                (self.focus != prev, KeyInputAction::None)
            }
            KeyCode::Up if no_ctrl_alt => {
                let prev = self.focus;
                if self.focus == KeyInputFocus::BaseUrl {
                    self.focus = if self.provider_picker_open {
                        KeyInputFocus::Provider
                    } else {
                        KeyInputFocus::Key
                    };
                } else if self.focus == KeyInputFocus::Provider {
                    self.focus = KeyInputFocus::Key;
                }
                (self.focus != prev, KeyInputAction::None)
            }
            KeyCode::Enter if no_ctrl_alt => self.handle_enter(),
            KeyCode::Char(ch) if no_ctrl_alt => {
                if !ch.is_ascii() {
                    let changed = !self.non_ascii_hint;
                    self.non_ascii_hint = true;
                    return (changed, KeyInputAction::None);
                }
                if ch.is_ascii_control() {
                    return (false, KeyInputAction::None);
                }
                self.non_ascii_hint = false;
                self.error = None;
                if self.focus == KeyInputFocus::BaseUrl {
                    self.base_url.push(ch);
                } else {
                    self.focus = KeyInputFocus::Key;
                    self.raw_key.push(ch);
                    self.detected_provider = Provider::detect(&self.raw_key);
                }
                (true, KeyInputAction::None)
            }
            _ => (false, KeyInputAction::None),
        }
    }

    fn cycle_provider(&mut self, forward: bool) {
        let len = ALL_PROVIDERS.len();
        let next_idx = match self.effective_provider() {
            Some(cur) => {
                let idx = ALL_PROVIDERS.iter().position(|&p| p == cur).unwrap_or(0);
                if forward {
                    (idx + 1) % len
                } else {
                    (idx + len - 1) % len
                }
            }
            None => {
                if forward {
                    0
                } else {
                    len - 1
                }
            }
        };
        self.selected_provider = Some(ALL_PROVIDERS[next_idx]);
        self.provider_picker_open = true;
        self.error = None;
    }

    fn handle_enter(&mut self) -> (bool, KeyInputAction) {
        let Some(secret) = SecretText::new(self.raw_key.clone()) else {
            self.error = Some("Paste an API key.".to_string());
            return (true, KeyInputAction::None);
        };

        let Some(provider) = self.effective_provider() else {
            // Provider::detect returned None: open provider selector without sending any request (C-7, U-2).
            self.provider_picker_open = true;
            self.selected_provider = Some(Provider::OpenAi);
            self.focus = KeyInputFocus::Provider;
            self.error = None;
            return (true, KeyInputAction::None);
        };

        if provider == Provider::Custom {
            let trimmed_url = self.base_url.trim().to_string();
            if trimmed_url.is_empty() {
                if self.focus != KeyInputFocus::BaseUrl {
                    self.focus = KeyInputFocus::BaseUrl;
                    self.error = None;
                } else {
                    self.error = Some("Enter an API base URL.".to_string());
                }
                return (true, KeyInputAction::None);
            }
            self.busy = true;
            self.error = None;
            return (
                true,
                KeyInputAction::Submit(SettingsCommand::SubmitKey {
                    key: secret,
                    provider: Some(Provider::Custom),
                    base_url: Some(trimmed_url),
                }),
            );
        }

        self.busy = true;
        self.error = None;
        (
            true,
            KeyInputAction::Submit(SettingsCommand::SubmitKey {
                key: secret,
                provider: self.selected_provider,
                base_url: None,
            }),
        )
    }
}

/// Side effect returned by [`ModelPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq)]
pub enum ModelPickerAction {
    /// No backend command needed.
    None,
    /// Send a [`SettingsCommand`] (e.g. `Choose`).
    Send(SettingsCommand),
    /// User pressed `Esc` to close the picker.
    Cancel,
}

/// Outcome returned by [`ModelPickerState::apply_settings_update`].
#[derive(Debug, Clone, PartialEq)]
pub enum ModelPickerUpdateResult {
    /// No follow-up command needed.
    None,
    /// Send a chained [`SettingsCommand`] (e.g. second probe `Reply` or `Apply`).
    SendNext(SettingsCommand),
    /// Model selection was persisted and applied.
    Applied(SettingsStatus),
}

/// Pure state for the U-3 filterable, scrollable model list with inline probe status.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPickerState {
    purpose: ModelPurpose,
    probe_both_then_apply: bool,
    include_same_as_translation: bool,
    chat: Vec<ModelInfo>,
    speech_count: usize,
    filter: String,
    selected: usize,
    scroll_top: usize,
    viewport_height: usize,
    probing: Option<(ModelPurpose, String)>,
    last_probed: Option<(String, u64)>,
    applying: bool,
    error: Option<String>,
}

impl ModelPickerState {
    /// Creates a new model picker from a [`SettingsUpdate::Models`] payload.
    #[must_use]
    pub fn new(
        purpose: ModelPurpose,
        probe_both_then_apply: bool,
        chat: Vec<ModelInfo>,
        speech_count: usize,
        initial_model: Option<&str>,
    ) -> Self {
        let include_same_as_translation = purpose == ModelPurpose::Notes;
        let selected = if include_same_as_translation {
            match initial_model.map(str::trim) {
                None | Some("") => 0,
                Some(target) => chat
                    .iter()
                    .position(|m| m.id == target)
                    .map_or(0, |pos| pos + 1),
            }
        } else {
            initial_model
                .and_then(|target| chat.iter().position(|m| m.id == target))
                .or_else(|| chat.iter().position(|m| m.suggested))
                .unwrap_or(0)
        };
        Self {
            purpose,
            probe_both_then_apply,
            include_same_as_translation,
            chat,
            speech_count,
            filter: String::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            probing: None,
            last_probed: None,
            applying: false,
            error: None,
        }
    }

    /// Returns the model purpose (`Translate` or `Reply`).
    #[must_use]
    pub fn purpose(&self) -> ModelPurpose {
        self.purpose
    }

    /// Returns whether this picker probes both `Translate` and `Reply` before applying.
    #[must_use]
    pub fn probe_both_then_apply(&self) -> bool {
        self.probe_both_then_apply
    }

    /// Returns the English label for this picker's purpose.
    #[must_use]
    pub const fn purpose_label(&self) -> &'static str {
        match self.purpose {
            ModelPurpose::Translate => "Translation model",
            ModelPurpose::Reply => "Reply model",
            ModelPurpose::Notes => "Notes model",
        }
    }

    /// Returns the current filter query string.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Returns the currently highlighted index within [`Self::filtered_models`].
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects filtered row `index` when not busy and within bounds (`liveui-plan` 4.1).
    ///
    /// Returns `true` when the highlighted row changed.
    pub fn select_row(&mut self, index: usize) -> bool {
        if self.is_busy() || index >= self.total_filtered_rows() || self.selected == index {
            return false;
        }
        self.selected = index;
        self.error = None;
        true
    }

    /// Returns the total chat model count before filtering.
    #[must_use]
    pub fn total_chat_count(&self) -> usize {
        self.chat.len()
    }

    /// Returns the speech model count returned by the provider.
    #[must_use]
    pub fn speech_count(&self) -> usize {
        self.speech_count
    }

    /// Returns `true` while a probe or apply command is in flight.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.probing.is_some() || self.applying
    }

    /// Returns the currently probing `(purpose, model_id)`, if any.
    #[must_use]
    pub fn probing(&self) -> Option<(ModelPurpose, &str)> {
        self.probing.as_ref().map(|(p, m)| (*p, m.as_str()))
    }

    /// Returns the last successfully probed `(model_id, latency_ms)`, if any.
    #[must_use]
    pub fn last_probed(&self) -> Option<(&str, u64)> {
        self.last_probed.as_ref().map(|(m, ms)| (m.as_str(), *ms))
    }

    /// Returns the latest probe/apply error message, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Returns `true` when the `"Same as translation"` row is currently visible at index 0.
    #[must_use]
    pub fn has_same_as_translation_row(&self) -> bool {
        if !self.include_same_as_translation {
            return false;
        }
        if self.filter.is_empty() {
            return true;
        }
        SAME_AS_TRANSLATION_LABEL
            .to_ascii_lowercase()
            .contains(&self.filter.to_ascii_lowercase())
    }

    /// Returns `true` when the `"Same as translation"` option is currently highlighted.
    #[must_use]
    pub fn is_same_as_translation_selected(&self) -> bool {
        self.has_same_as_translation_row() && self.selected == 0
    }

    /// Returns total visible selectable rows (including `"Same as translation"` when shown).
    #[must_use]
    pub fn total_filtered_rows(&self) -> usize {
        usize::from(self.has_same_as_translation_row()) + self.filtered_models().len()
    }

    /// Returns chat models matching `self.filter` (case-insensitive substring match, U-3).
    #[must_use]
    pub fn filtered_models(&self) -> Vec<&ModelInfo> {
        if self.filter.is_empty() {
            return self.chat.iter().collect();
        }
        let needle = self.filter.to_ascii_lowercase();
        self.chat
            .iter()
            .filter(|m| m.id.to_ascii_lowercase().contains(&needle))
            .collect()
    }

    /// Returns the currently highlighted model, if a concrete model is selected.
    #[must_use]
    pub fn selected_model(&self) -> Option<&ModelInfo> {
        let filtered = self.filtered_models();
        if self.has_same_as_translation_row() {
            if self.selected == 0 {
                None
            } else {
                filtered.get(self.selected - 1).copied()
            }
        } else {
            filtered.get(self.selected).copied()
        }
    }

    /// Synchronizes scroll offset so `self.selected` stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize, total: usize) -> usize {
        self.viewport_height = viewport_height;
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        if self.selected >= total {
            self.selected = total - 1;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.selected < self.scroll_top {
            self.scroll_top = self.selected;
        } else if self.selected >= self.scroll_top.saturating_add(viewport_height) {
            self.scroll_top = self
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    /// Appends pasted non-control text into the filter query.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        if self.is_busy() {
            return false;
        }
        let cleaned: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if cleaned.is_empty() {
            return false;
        }
        self.filter.push_str(&cleaned);
        self.selected = 0;
        self.scroll_top = 0;
        self.error = None;
        true
    }

    /// Handles a key press inside the model picker (U-3).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ModelPickerAction) {
        let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            self.probing = None;
            self.applying = false;
            return (true, ModelPickerAction::Cancel);
        }

        if self.is_busy() {
            return (false, ModelPickerAction::None);
        }

        if ctrl_only && matches!(key.code, KeyCode::Char('u' | 'U')) {
            if self.filter.is_empty() {
                return (false, ModelPickerAction::None);
            }
            self.filter.clear();
            self.selected = 0;
            self.scroll_top = 0;
            self.error = None;
            return (true, ModelPickerAction::None);
        }

        let filtered_len = self.total_filtered_rows();

        match key.code {
            KeyCode::Up if no_ctrl_alt => {
                if filtered_len == 0 || self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                self.selected -= 1;
                self.error = None;
                (true, ModelPickerAction::None)
            }
            KeyCode::Down if no_ctrl_alt => {
                if filtered_len == 0 || self.selected + 1 >= filtered_len {
                    return (false, ModelPickerAction::None);
                }
                self.selected += 1;
                self.error = None;
                (true, ModelPickerAction::None)
            }
            KeyCode::PageUp if no_ctrl_alt => {
                if filtered_len == 0 || self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = self.selected.saturating_sub(step);
                self.error = None;
                (true, ModelPickerAction::None)
            }
            KeyCode::PageDown if no_ctrl_alt => {
                if filtered_len == 0 {
                    return (false, ModelPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next = self.selected.saturating_add(step).min(filtered_len - 1);
                let changed = next != self.selected;
                self.selected = next;
                if changed {
                    self.error = None;
                }
                (changed, ModelPickerAction::None)
            }
            KeyCode::Home if no_ctrl_alt => {
                if self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                self.selected = 0;
                self.error = None;
                (true, ModelPickerAction::None)
            }
            KeyCode::End if no_ctrl_alt => {
                if filtered_len == 0 {
                    return (false, ModelPickerAction::None);
                }
                let last = filtered_len - 1;
                if self.selected == last {
                    return (false, ModelPickerAction::None);
                }
                self.selected = last;
                self.error = None;
                (true, ModelPickerAction::None)
            }
            KeyCode::Backspace if no_ctrl_alt => {
                let popped = self.filter.pop().is_some();
                if popped {
                    self.selected = 0;
                    self.scroll_top = 0;
                    self.error = None;
                }
                (popped, ModelPickerAction::None)
            }
            KeyCode::Enter if no_ctrl_alt => {
                if self.is_same_as_translation_selected() {
                    self.probing = None;
                    self.last_probed = None;
                    self.applying = true;
                    self.error = None;
                    return (
                        true,
                        ModelPickerAction::Send(SettingsCommand::Choose {
                            purpose: self.purpose,
                            model: String::new(),
                        }),
                    );
                }
                let Some(model) = self.selected_model() else {
                    return (false, ModelPickerAction::None);
                };
                let model_id = model.id.clone();
                self.probing = Some((self.purpose, model_id.clone()));
                self.last_probed = None;
                self.error = None;
                (
                    true,
                    ModelPickerAction::Send(SettingsCommand::Choose {
                        purpose: self.purpose,
                        model: model_id,
                    }),
                )
            }
            KeyCode::Char(ch) if no_ctrl_alt && !ch.is_control() => {
                self.filter.push(ch);
                self.selected = 0;
                self.scroll_top = 0;
                self.error = None;
                (true, ModelPickerAction::None)
            }
            _ => (false, ModelPickerAction::None),
        }
    }

    /// Applies an incoming [`SettingsUpdate`] while this picker is active.
    pub fn apply_settings_update(
        &mut self,
        update: &SettingsUpdate,
    ) -> (bool, ModelPickerUpdateResult) {
        match update {
            SettingsUpdate::Busy(SettingsTask::Probing(purpose)) => {
                if let Some((ref mut cur_p, _)) = self.probing {
                    *cur_p = *purpose;
                }
                (true, ModelPickerUpdateResult::None)
            }
            SettingsUpdate::Busy(SettingsTask::Applying) => {
                self.applying = true;
                (true, ModelPickerUpdateResult::None)
            }
            SettingsUpdate::Probed {
                purpose,
                model,
                latency_ms,
            } => {
                if !model.is_empty() {
                    self.last_probed = Some((model.clone(), *latency_ms));
                } else {
                    self.last_probed = None;
                }
                if self.probe_both_then_apply && *purpose == ModelPurpose::Translate {
                    self.probing = Some((ModelPurpose::Reply, model.clone()));
                    (
                        true,
                        ModelPickerUpdateResult::SendNext(SettingsCommand::Choose {
                            purpose: ModelPurpose::Reply,
                            model: model.clone(),
                        }),
                    )
                } else {
                    self.probing = None;
                    self.applying = true;
                    (
                        true,
                        ModelPickerUpdateResult::SendNext(SettingsCommand::Apply),
                    )
                }
            }
            SettingsUpdate::Applied(status) => {
                self.probing = None;
                self.applying = false;
                self.error = None;
                (true, ModelPickerUpdateResult::Applied(status.clone()))
            }
            SettingsUpdate::Failed {
                task: SettingsTask::Probing(_) | SettingsTask::Applying,
                reason,
            } => {
                self.probing = None;
                self.applying = false;
                self.error = Some(reason.clone());
                (true, ModelPickerUpdateResult::None)
            }
            _ => (false, ModelPickerUpdateResult::None),
        }
    }
}

/// Formats model token pricing in USD per 1M tokens (`"$0.75 / $4.50"`, U-3).
#[must_use]
pub fn format_model_price(price: &Price) -> String {
    format!("${:.2} / ${:.2}", price.input, price.output)
}

/// Formats a model probe duration as `"Test 0.8s"` (U-3, U-4).
#[must_use]
pub fn format_probe_seconds(latency_ms: u64) -> String {
    format!("Test {:.1}s", (latency_ms as f64) / 1_000.0)
}

/// Side effect returned by [`DestinationPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq)]
pub enum DestinationPickerAction {
    /// No backend command needed.
    None,
    /// Send [`SettingsCommand::SetExport`] for the selected destination.
    Select(NotesExport),
    /// User pressed `Esc` to close the destination picker.
    Cancel,
}

/// Pure state for the Notes `Export to` destination selector (`notes-plan` N-U5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationPickerState {
    items: Vec<Destination>,
    problems: Vec<String>,
    selected: usize,
    scroll_top: usize,
    viewport_height: usize,
}

impl DestinationPickerState {
    /// Creates a new destination picker prepending `"Off"` above discovered destinations.
    #[must_use]
    pub fn new(discovered: Vec<Destination>, problems: Vec<String>, current: &NotesExport) -> Self {
        let mut items = Vec::with_capacity(discovered.len() + 1);
        items.push(Destination {
            export: NotesExport::Off,
            label: NotesExport::Off.label(),
        });
        for dest in discovered {
            if dest.export != NotesExport::Off {
                items.push(dest);
            }
        }
        let selected = items
            .iter()
            .position(|d| match (&d.export, current) {
                (NotesExport::Notion { parent: a, .. }, NotesExport::Notion { parent: b, .. }) => {
                    a == b
                }
                _ => d.export == *current,
            })
            .unwrap_or(0);
        Self {
            items,
            problems,
            selected,
            scroll_top: 0,
            viewport_height: 0,
        }
    }

    /// Returns the selectable destinations (`Off` first, followed by discovered targets).
    #[must_use]
    pub fn items(&self) -> &[Destination] {
        &self.items
    }

    /// Returns non-selectable discovery problem lines shown below the list in muted text.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Returns the currently highlighted destination index within [`Self::items`].
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects destination row `index` when within bounds (`liveui-plan` 4.1).
    ///
    /// Returns `true` when the highlighted row changed.
    pub fn select_row(&mut self, index: usize) -> bool {
        if index >= self.items.len() || self.selected == index {
            return false;
        }
        self.selected = index;
        true
    }

    /// Returns the currently highlighted [`NotesExport`] value.
    #[must_use]
    pub fn selected_export(&self) -> NotesExport {
        self.items
            .get(self.selected)
            .map_or(NotesExport::Off, |d| d.export.clone())
    }

    /// Synchronizes scroll offset so `self.selected` stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize) -> usize {
        self.viewport_height = viewport_height;
        let total = self.items.len();
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        if self.selected >= total {
            self.selected = total - 1;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.selected < self.scroll_top {
            self.scroll_top = self.selected;
        } else if self.selected >= self.scroll_top.saturating_add(viewport_height) {
            self.scroll_top = self
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    /// Handles a key press inside the destination picker (never selects problem lines).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, DestinationPickerAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            return (true, DestinationPickerAction::Cancel);
        }
        if !no_ctrl_alt {
            return (false, DestinationPickerAction::None);
        }

        let len = self.items.len();
        match key.code {
            KeyCode::Up => {
                if len == 0 || self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                self.selected -= 1;
                (true, DestinationPickerAction::None)
            }
            KeyCode::Down => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, DestinationPickerAction::None);
                }
                self.selected += 1;
                (true, DestinationPickerAction::None)
            }
            KeyCode::PageUp => {
                if len == 0 || self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = self.selected.saturating_sub(step);
                (true, DestinationPickerAction::None)
            }
            KeyCode::PageDown => {
                if len == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next = self.selected.saturating_add(step).min(len - 1);
                let changed = next != self.selected;
                self.selected = next;
                (changed, DestinationPickerAction::None)
            }
            KeyCode::Home => {
                if self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                self.selected = 0;
                (true, DestinationPickerAction::None)
            }
            KeyCode::End => {
                if len == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let last = len - 1;
                if self.selected == last {
                    return (false, DestinationPickerAction::None);
                }
                self.selected = last;
                (true, DestinationPickerAction::None)
            }
            KeyCode::Enter => (
                true,
                DestinationPickerAction::Select(self.selected_export()),
            ),
            _ => (false, DestinationPickerAction::None),
        }
    }
}

/// Selectable entry inside the Settings `Review` action menu (`review-plan` R-19, RV-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMenuItem {
    /// Trigger an immediate background review check (`Check now`).
    CheckNow,
    /// Open the Notion review database picker.
    SelectDatabase {
        /// `true` when replacing an already configured Notion review database.
        already_configured: bool,
    },
    /// Disable automatic meeting brief review (`Off`).
    TurnOff,
}

impl ReviewMenuItem {
    /// English label shown for this entry in the small Review action list.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CheckNow => REVIEW_CHECK_NOW_LABEL,
            Self::SelectDatabase {
                already_configured: false,
            } => "Select database",
            Self::SelectDatabase {
                already_configured: true,
            } => "Change database",
            Self::TurnOff => "Off",
        }
    }
}

/// Side effect returned by [`ReviewMenuState::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMenuAction {
    /// No backend command needed.
    None,
    /// Send [`SettingsCommand::CheckReviews`].
    CheckNow,
    /// Send [`SettingsCommand::ListReviewDatabases`].
    SelectDatabase,
    /// Send [`SettingsCommand::SetReview`] with `false`.
    TurnOff,
    /// User pressed `Esc` to close the menu.
    Cancel,
}

/// Pure state for the small Review action list shown when pressing `Enter` on `Review` while On
/// (`review-plan` R-19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewMenuState {
    items: Vec<ReviewMenuItem>,
    selected: usize,
}

impl ReviewMenuState {
    /// Builds the Review action list for the active [`NotesExport`] target.
    #[must_use]
    pub fn for_export(export: &NotesExport) -> Self {
        let items = match export {
            NotesExport::Off | NotesExport::Obsidian { .. } => {
                vec![ReviewMenuItem::CheckNow, ReviewMenuItem::TurnOff]
            }
            NotesExport::Notion { review_db, .. } => {
                let has_db = review_db.as_deref().is_some_and(|s| !s.trim().is_empty());
                if has_db {
                    vec![
                        ReviewMenuItem::CheckNow,
                        ReviewMenuItem::SelectDatabase {
                            already_configured: true,
                        },
                        ReviewMenuItem::TurnOff,
                    ]
                } else {
                    vec![
                        ReviewMenuItem::SelectDatabase {
                            already_configured: false,
                        },
                        ReviewMenuItem::CheckNow,
                        ReviewMenuItem::TurnOff,
                    ]
                }
            }
        };
        Self { items, selected: 0 }
    }

    /// Returns the menu items in display order.
    #[must_use]
    pub fn items(&self) -> &[ReviewMenuItem] {
        &self.items
    }

    /// Returns the currently highlighted menu index.
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects menu row `index` when within bounds (`liveui-plan` 4.1).
    pub fn select_row(&mut self, index: usize) -> bool {
        if index >= self.items.len() || self.selected == index {
            return false;
        }
        self.selected = index;
        true
    }

    /// Handles a key press inside the small Review menu.
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ReviewMenuAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            return (true, ReviewMenuAction::Cancel);
        }
        if !no_ctrl_alt {
            return (false, ReviewMenuAction::None);
        }

        let len = self.items.len();
        match key.code {
            KeyCode::Up => {
                if len == 0 || self.selected == 0 {
                    return (false, ReviewMenuAction::None);
                }
                self.selected -= 1;
                (true, ReviewMenuAction::None)
            }
            KeyCode::Down => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, ReviewMenuAction::None);
                }
                self.selected += 1;
                (true, ReviewMenuAction::None)
            }
            KeyCode::Home => {
                if self.selected == 0 {
                    return (false, ReviewMenuAction::None);
                }
                self.selected = 0;
                (true, ReviewMenuAction::None)
            }
            KeyCode::End => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, ReviewMenuAction::None);
                }
                self.selected = len - 1;
                (true, ReviewMenuAction::None)
            }
            KeyCode::Enter => {
                let Some(item) = self.items.get(self.selected).copied() else {
                    return (false, ReviewMenuAction::None);
                };
                let action = match item {
                    ReviewMenuItem::CheckNow => ReviewMenuAction::CheckNow,
                    ReviewMenuItem::SelectDatabase { .. } => ReviewMenuAction::SelectDatabase,
                    ReviewMenuItem::TurnOff => ReviewMenuAction::TurnOff,
                };
                (true, action)
            }
            _ => (false, ReviewMenuAction::None),
        }
    }
}

/// Side effect returned by [`ReviewDbPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewDbPickerAction {
    /// No backend command needed.
    None,
    /// Persist the selected Notion review database (and optionally enable review afterwards).
    Select {
        /// Selected Notion database identifier.
        id: String,
        /// Selected Notion database display title.
        title: String,
        /// `true` when turning review from Off to On after selecting a database.
        enable_after_select: bool,
    },
    /// User pressed `Esc` to close the picker.
    Cancel,
}

/// Pure state for the Notion review database picker (`review-plan` R-19, RV-10).
///
/// Databases where `valid == false` are shown dimmed and cannot be selected by keyboard or mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDbPickerState {
    items: Vec<ReviewDatabase>,
    problems: Vec<String>,
    selected: Option<usize>,
    scroll_top: usize,
    viewport_height: usize,
    enable_after_select: bool,
}

impl ReviewDbPickerState {
    /// Creates a new Notion review database picker, preselecting `current_db_id` if valid or the
    /// first valid candidate otherwise.
    #[must_use]
    pub fn new(
        items: Vec<ReviewDatabase>,
        problems: Vec<String>,
        current_db_id: Option<&str>,
        enable_after_select: bool,
    ) -> Self {
        let selected = current_db_id
            .and_then(|cur| items.iter().position(|db| db.valid && db.id == cur))
            .or_else(|| items.iter().position(|db| db.valid));
        Self {
            items,
            problems,
            selected,
            scroll_top: 0,
            viewport_height: 0,
            enable_after_select,
        }
    }

    /// Returns all discovered Notion databases (both valid and dimmed invalid entries).
    #[must_use]
    pub fn items(&self) -> &[ReviewDatabase] {
        &self.items
    }

    /// Returns non-selectable discovery problem lines shown below the list in muted text.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Returns the currently highlighted valid database index, or `None` when none are valid.
    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns `true` when at least one listed database lacks the required `Status` values.
    #[must_use]
    pub fn has_invalid_items(&self) -> bool {
        self.items.iter().any(|db| !db.valid)
    }

    /// Returns whether review should be enabled after selecting a database.
    #[must_use]
    pub fn enable_after_select(&self) -> bool {
        self.enable_after_select
    }

    /// Selects database row `index` only if it is within bounds and `valid == true`.
    pub fn select_row(&mut self, index: usize) -> bool {
        if !self.items.get(index).is_some_and(|db| db.valid) {
            return false;
        }
        if self.selected == Some(index) {
            return false;
        }
        self.selected = Some(index);
        true
    }

    /// Synchronizes scroll offset so `self.selected` (when present) stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize) -> usize {
        self.viewport_height = viewport_height;
        let total = self.items.len();
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if let Some(sel) = self.selected {
            if sel < self.scroll_top {
                self.scroll_top = sel;
            } else if sel >= self.scroll_top.saturating_add(viewport_height) {
                self.scroll_top = sel.saturating_add(1).saturating_sub(viewport_height);
            }
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    fn valid_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, db)| db.valid.then_some(i))
            .collect()
    }

    /// Handles a key press inside the Notion review database picker (never selects invalid rows).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ReviewDbPickerAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            return (true, ReviewDbPickerAction::Cancel);
        }
        if !no_ctrl_alt {
            return (false, ReviewDbPickerAction::None);
        }

        let valid = self.valid_indices();
        if valid.is_empty() {
            return (false, ReviewDbPickerAction::None);
        }
        let cur_pos = self
            .selected
            .and_then(|sel| valid.iter().position(|&idx| idx == sel))
            .unwrap_or(0);

        match key.code {
            KeyCode::Up => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos - 1]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::Down => {
                if cur_pos + 1 >= valid.len() {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos + 1]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::PageUp => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = Some(valid[cur_pos.saturating_sub(step)]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::PageDown => {
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next_pos = cur_pos.saturating_add(step).min(valid.len() - 1);
                let changed = next_pos != cur_pos;
                self.selected = Some(valid[next_pos]);
                (changed, ReviewDbPickerAction::None)
            }
            KeyCode::Home => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[0]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::End => {
                let last = valid.len() - 1;
                if cur_pos == last {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[last]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::Enter => {
                let Some(idx) = self.selected else {
                    return (false, ReviewDbPickerAction::None);
                };
                let Some(db) = self.items.get(idx).filter(|db| db.valid) else {
                    return (false, ReviewDbPickerAction::None);
                };
                let title = if db.title.trim().is_empty() {
                    db.id.clone()
                } else {
                    db.title.clone()
                };
                (
                    true,
                    ReviewDbPickerAction::Select {
                        id: db.id.clone(),
                        title,
                        enable_after_select: self.enable_after_select,
                    },
                )
            }
            _ => (false, ReviewDbPickerAction::None),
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
    /// Live Captions recognition language (`Caption language`).
    CaptionLocale,
    /// Translation and reply-gloss language (`Translate to`).
    TargetLang,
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
    /// All ten selectable rows in display order.
    pub const ALL: [SettingsRow; 10] = [
        Self::Provider,
        Self::Key,
        Self::TranslateModel,
        Self::ReplyModel,
        Self::CaptionLocale,
        Self::TargetLang,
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
    /// Waiting for `SettingsUpdate::Models` after `Enter` on a model row.
    LoadingModels {
        /// Purpose whose model list is being fetched.
        purpose: ModelPurpose,
    },
    /// U-3 model picker expanded under the selected model row (or after a new key).
    ModelPicker(ModelPickerState),
    /// Inline language selector on the `Caption language` or `Translate to` row.
    LangEdit {
        /// Which language row is being edited.
        row: LangPanelRow,
        /// Currently highlighted caption recognition locale.
        selected_caption: Option<CaptionLocale>,
        /// Original caption locale when edit opened.
        original_caption: Option<CaptionLocale>,
        /// Currently highlighted translation target language.
        selected_target: Lang,
        /// Original target language when edit opened.
        original_target: Lang,
    },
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

/// State owned by [`crate::TuiState`] for the Settings tab (`onboard-plan` U-4, `notes-plan` N-U5/N-U6,
/// `review-plan` R-19).
#[derive(Debug, Clone)]
pub struct SettingsTabState {
    /// Currently selected top-level settings row.
    pub selected_row: SettingsRow,
    /// Active sub-view (`Overview`, `KeyInput`, `LoadingModels`, `ModelPicker`, `LangEdit`,
    /// `LoadingDestinations`, `DestinationPicker`, `ReviewMenu`, `LoadingReviewDatabases`,
    /// or `ReviewDbPicker`).
    pub sub_view: SettingsSubView,
    /// Two-step `Delete` confirmation expiry on the `Key` row.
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
            sub_view: SettingsSubView::Overview,
            pending_key_remove: None,
            translate_probe: None,
            reply_probe: None,
            notes_probe: None,
            overview_scroll_top: 0,
            alert: None,
            pending_enable_review: false,
        }
    }

    /// Returns `true` when an async operation (listing, probing, applying, destination lookup,
    /// or review database lookup) requires spinner ticks.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        match &self.sub_view {
            SettingsSubView::Overview
            | SettingsSubView::LangEdit { .. }
            | SettingsSubView::DestinationPicker(_)
            | SettingsSubView::ReviewMenu(_)
            | SettingsSubView::ReviewDbPicker(_) => false,
            SettingsSubView::KeyInput(input) => input.is_busy(),
            SettingsSubView::LoadingModels { .. }
            | SettingsSubView::LoadingDestinations
            | SettingsSubView::LoadingReviewDatabases { .. } => true,
            SettingsSubView::ModelPicker(picker) => picker.is_busy(),
        }
    }

    /// Returns `true` when a sub-view captures all keyboard input (including `Tab` and `q`).
    #[must_use]
    pub fn captures_all_keys(&self) -> bool {
        !matches!(self.sub_view, SettingsSubView::Overview)
    }

    /// Arms or confirms the two-step key deletion timer (U-4).
    pub fn press_delete_key(
        &mut self,
        has_key: bool,
        now: Instant,
    ) -> (bool, Option<SettingsCommand>) {
        if !has_key || self.selected_row != SettingsRow::Key {
            return (false, None);
        }
        let confirmed = self.pending_key_remove.is_some_and(|expires| now < expires);
        if confirmed {
            self.pending_key_remove = None;
            self.alert = None;
            (true, Some(SettingsCommand::RemoveKey))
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

// ---- Shared rendering helpers (U-2, U-3, U-4) ----

type StyledSpanLine = Vec<(String, Style)>;
type HitSpanLine = Vec<(String, Style, Option<HitTarget>)>;

fn render_span_line_clipped(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style)],
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    for (text, style) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            buf.set_stringn(x.saturating_add(cursor as u16), y, &clipped, w, *style);
            cursor = cursor.saturating_add(w);
        }
    }
}

fn render_span_line_clipped_with_hits(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style, Option<HitTarget>)],
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for (text, style, target) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            let cell_x = x.saturating_add(cursor as u16);
            buf.set_stringn(cell_x, y, &clipped, w, *style);
            let w_u16 = w as u16;
            match (active_hit, *target) {
                (Some((hx, hw, ht)), Some(t)) if ht == t && hx.saturating_add(hw) == cell_x => {
                    active_hit = Some((hx, hw.saturating_add(w_u16), ht));
                }
                (prev, next) => {
                    if let Some((hx, hw, ht)) = prev {
                        hit_map.push(Rect::new(hx, y, hw, 1), ht);
                    }
                    active_hit = next.map(|t| (cell_x, w_u16, t));
                }
            }
            cursor = cursor.saturating_add(w);
        }
    }
    if let Some((hx, hw, ht)) = active_hit {
        hit_map.push(Rect::new(hx, y, hw, 1), ht);
    }
}

fn render_spinner_line(
    x: u16,
    y: u16,
    max_width: usize,
    label: &str,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    buf: &mut Buffer,
) {
    if max_width == 0 {
        return;
    }
    let muted = theme.muted();
    let throbber = Throbber::default()
        .style(muted)
        .throbber_style(muted)
        .throbber_set(BRAILLE_SIX)
        .use_type(WhichUse::Spin);
    let spin_w = max_width.min(2) as u16;
    StatefulWidget::render(throbber, Rect::new(x, y, spin_w, 1), buf, throbber_state);
    if max_width > 2 {
        let clipped = truncate_to_width(label, max_width - 2);
        buf.set_stringn(x.saturating_add(2), y, &clipped, max_width - 2, muted);
    }
}

/// Renders the interactive rows of [`KeyInputState`] (masked key, detected provider / selector,
/// custom URL row, non-ASCII hint, busy spinner, error) starting at `area.y` and returns the
/// number of rows consumed.
pub fn render_key_input_rows(
    area: Rect,
    input: &KeyInputState,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    buf: &mut Buffer,
) -> u16 {
    if area.width == 0 || area.height == 0 {
        return 0;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();

    let mut y = area.y;
    let end_y = area.y.saturating_add(area.height);

    // 1. Key line: "Key  ●●●●●●●●●●●●…f2a9   OpenAI key detected"
    if y < end_y {
        let masked = input.masked_key_display();
        let key_style = if input.focus() == KeyInputFocus::Key {
            primary_bold
        } else {
            body
        };
        let mut spans: StyledSpanLine = vec![("Key  ".to_string(), muted)];
        if masked.is_empty() {
            spans.push(("_".to_string(), key_style));
        } else {
            spans.push((masked, key_style));
        }
        if !input.is_provider_picker_open() {
            if let Some(detected) = input.detected_provider() {
                spans.push((format!("   {} key detected", detected.label()), muted));
            }
        }
        render_span_line_clipped(area.x, y, width, &spans, buf);
        y = y.saturating_add(1);
    }

    // 2. Optional provider selector row (shown when Provider::detect == None + Enter, or after ←→).
    if input.is_provider_picker_open() && y < end_y {
        let provider = input.effective_provider().unwrap_or(Provider::OpenAi);
        let val_style = if input.focus() == KeyInputFocus::Provider {
            primary_bold
        } else {
            body
        };
        let spans: StyledSpanLine = vec![
            ("Provider  ".to_string(), muted),
            ("← ".to_string(), muted),
            (provider.label().to_string(), val_style),
            (" →".to_string(), muted),
        ];
        render_span_line_clipped(area.x, y, width, &spans, buf);
        y = y.saturating_add(1);
    }

    // 3. Optional Custom base URL input line.
    if input.effective_provider() == Some(Provider::Custom) && y < end_y {
        let url_focused = input.focus() == KeyInputFocus::BaseUrl;
        let url_style = if url_focused { primary_bold } else { body };
        let mut spans: StyledSpanLine = vec![("Base URL  ".to_string(), muted)];
        if input.base_url().is_empty() {
            if url_focused {
                spans.push(("_".to_string(), url_style));
            } else {
                spans.push(("https://...".to_string(), muted));
            }
        } else if url_focused {
            spans.push((format!("{}_", input.base_url()), url_style));
        } else {
            spans.push((input.base_url().to_string(), url_style));
        }
        render_span_line_clipped(area.x, y, width, &spans, buf);
        y = y.saturating_add(1);
    }

    // 4. Optional non-ASCII warning in muted style (U-2).
    if input.non_ascii_hint() && y < end_y {
        let clipped = truncate_to_width(NON_ASCII_KEY_HINT, width);
        buf.set_stringn(area.x, y, &clipped, width, muted);
        y = y.saturating_add(1);
    }

    // 5. Optional busy spinner while listing models.
    if input.is_busy() && y < end_y {
        render_spinner_line(
            area.x,
            y,
            width,
            "Loading models…",
            theme,
            throbber_state,
            buf,
        );
        y = y.saturating_add(1);
    }

    // 6. Optional red error line.
    if let Some(err) = input.error() {
        if y < end_y {
            let clipped = truncate_to_width(err, width);
            buf.set_stringn(area.x, y, &clipped, width, danger);
            y = y.saturating_add(1);
        }
    }

    y.saturating_sub(area.y)
}

/// Renders the U-3 model picker into `area`, with optional vertical scrollbar in `sb_area`.
///
/// When `show_bottom_hints` is `true`, renders the U-3 key hint line directly below the summary
/// line (used in the Settings tab inline expansion; first-run renders hints on the screen footer).
#[allow(clippy::too_many_arguments)]
pub fn render_model_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ModelPickerState,
    show_bottom_hints: bool,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();

    // Row 0: "<purpose>  <filter>_                 Type to filter"
    let header_y = area.y;
    let label = picker.purpose_label();
    let left_prefix = format!("{label}  ");
    let filter_disp = format!("{}_", picker.filter());
    let left_w = display_width(&left_prefix).saturating_add(display_width(&filter_disp));
    let right_hint = "Type to filter";
    let right_w = display_width(right_hint);

    let left_spans: StyledSpanLine = vec![(left_prefix, muted), (filter_disp, primary_bold)];
    render_span_line_clipped(area.x, header_y, width, &left_spans, buf);
    if left_w.saturating_add(2).saturating_add(right_w) <= width {
        let rx = area.x.saturating_add(width.saturating_sub(right_w) as u16);
        buf.set_stringn(rx, header_y, right_hint, right_w, muted);
    }

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    // Reserve footer rows at the bottom of the picker block: error (0..1) + summary (1) + hints (0..1).
    let has_error = picker.error().is_some();
    let error_rows = u16::from(has_error);
    let hint_rows = u16::from(show_bottom_hints);
    let summary_rows = 1u16;
    let reserved = error_rows
        .saturating_add(summary_rows)
        .saturating_add(hint_rows);

    let list_h_u16 = rem_after_header.saturating_sub(reserved);
    let list_y = header_y.saturating_add(1);

    // Build filtered view (including optional "Same as translation" row for Notes) and sync scroll.
    enum PickerEntry {
        SameAsTranslation,
        Model(String, bool, Option<Price>),
    }

    let mut entries: Vec<PickerEntry> = Vec::new();
    if picker.has_same_as_translation_row() {
        entries.push(PickerEntry::SameAsTranslation);
    }
    for m in picker.filtered_models() {
        entries.push(PickerEntry::Model(m.id.clone(), m.suggested, m.price));
    }
    let total = entries.len();
    let list_h = usize::from(list_h_u16);
    let scroll_top = picker.sync_scroll(list_h, total);
    let selected = picker.selected();
    let probing_id = picker.probing().map(|(_, m)| m.to_string());
    let last_probed = picker.last_probed().map(|(m, ms)| (m.to_string(), ms));

    if list_h > 0 {
        if total == 0 {
            let empty_msg = truncate_to_width("  No matching models", width);
            buf.set_stringn(area.x, list_y, &empty_msg, width, muted);
        } else {
            let visible = &entries[scroll_top..total.min(scroll_top.saturating_add(list_h))];
            let max_id_w = visible
                .iter()
                .map(|entry| match entry {
                    PickerEntry::SameAsTranslation => display_width(SAME_AS_TRANSLATION_LABEL),
                    PickerEntry::Model(id, _, _) => display_width(id),
                })
                .max()
                .unwrap_or(12)
                .clamp(16, width.saturating_sub(6).max(16));

            for (row_offset, entry) in visible.iter().enumerate() {
                let idx = scroll_top + row_offset;
                let y = list_y.saturating_add(row_offset as u16);
                let is_selected = idx == selected;
                let id_style = if is_selected { primary_bold } else { body };

                match entry {
                    PickerEntry::SameAsTranslation => {
                        let spans: StyledSpanLine = vec![
                            ("  ".to_string(), muted),
                            (SAME_AS_TRANSLATION_LABEL.to_string(), id_style),
                        ];
                        render_span_line_clipped(area.x, y, width, &spans, buf);
                    }
                    PickerEntry::Model(id, suggested, price) => {
                        let is_probing_this = probing_id.as_deref() == Some(id.as_str());
                        let probed_ms = last_probed
                            .as_ref()
                            .filter(|(m, _)| m == id)
                            .map(|(_, ms)| *ms);

                        let id_w = display_width(id);
                        let pad_after_id = max_id_w.saturating_sub(id_w).saturating_add(4);

                        let mut spans: StyledSpanLine =
                            vec![("  ".to_string(), muted), (id.clone(), id_style)];

                        let mut meta_parts: Vec<String> = Vec::new();
                        if *suggested {
                            meta_parts.push("Default".to_string());
                        }
                        if let Some(p) = price {
                            meta_parts.push(format_model_price(p));
                        }

                        if is_probing_this {
                            let prefix_w = 2usize.saturating_add(id_w);
                            render_span_line_clipped(area.x, y, width, &spans, buf);
                            let spin_offset = prefix_w.saturating_add(3);
                            if spin_offset < width {
                                render_spinner_line(
                                    area.x.saturating_add(spin_offset as u16),
                                    y,
                                    width.saturating_sub(spin_offset),
                                    "Testing…",
                                    theme,
                                    throbber_state,
                                    buf,
                                );
                            }
                        } else {
                            if let Some(ms) = probed_ms {
                                meta_parts.push(format_probe_seconds(ms));
                            }
                            if !meta_parts.is_empty() {
                                spans.push((" ".repeat(pad_after_id), muted));
                                spans.push((meta_parts.join("      "), muted));
                            }
                            render_span_line_clipped(area.x, y, width, &spans, buf);
                        }
                    }
                }
                hit_map.push(
                    Rect::new(area.x, y, area.width, 1),
                    HitTarget::PickerRow(idx),
                );
            }

            if total > list_h {
                if let Some(sb) = sb_area {
                    let max_scroll = total.saturating_sub(list_h);
                    let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                        .viewport_content_length(list_h)
                        .position(scroll_top.min(max_scroll));
                    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                        .begin_symbol(None)
                        .end_symbol(None)
                        .track_symbol(None)
                        .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                        .thumb_style(theme.rule());
                    StatefulWidget::render(
                        scrollbar,
                        Rect::new(sb.x, list_y, 1, list_h_u16),
                        buf,
                        &mut sb_state,
                    );
                }
            }
        }
    }

    // Place error, summary, and hints right after the rendered rows (or at bottom when full).
    let rows_used = if total == 0 {
        1u16.min(list_h_u16)
    } else {
        (total.min(list_h)) as u16
    };
    let mut footer_y = list_y.saturating_add(rows_used);
    let max_y = area.y.saturating_add(area.height);

    if let Some(err) = picker.error() {
        if footer_y < max_y {
            let clipped = truncate_to_width(err, width);
            buf.set_stringn(area.x, footer_y, &clipped, width, danger);
            footer_y = footer_y.saturating_add(1);
        }
    }

    if footer_y < max_y {
        let chat_n = picker.total_chat_count();
        let chat_word = if chat_n == 1 {
            "chat model"
        } else {
            "chat models"
        };
        let summary = if picker.speech_count() > 0 {
            let speech_n = picker.speech_count();
            let speech_word = if speech_n == 1 {
                "speech-to-text model"
            } else {
                "speech-to-text models"
            };
            let full = format!("{chat_n} {chat_word} · {speech_n} {speech_word} (for future use)");
            if display_width(&full) <= width {
                full
            } else {
                format!("{chat_n} {chat_word} · {speech_n} {speech_word}")
            }
        } else {
            format!("{chat_n} {chat_word}")
        };
        let clipped = truncate_to_width(&summary, width);
        buf.set_stringn(area.x, footer_y, &clipped, width, muted);
        footer_y = footer_y.saturating_add(1);
    }

    if show_bottom_hints && footer_y < max_y {
        let hint_spans: HitSpanLine = vec![
            ("↑".to_string(), body, Some(HitTarget::Key(KeyCode::Up))),
            ("↓".to_string(), body, Some(HitTarget::Key(KeyCode::Down))),
            (" Select   ".to_string(), muted, None),
            (
                "Enter".to_string(),
                body,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            (
                " Test and select".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            ("   ".to_string(), muted, None),
            ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
            (
                " Close".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Esc)),
            ),
        ];
        render_span_line_clipped_with_hits(area.x, footer_y, width, &hint_spans, hit_map, buf);
    }
}

/// Renders the Notes `Export to` destination picker (`notes-plan` N-U5) inside `area`.
pub fn render_destination_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut DestinationPickerState,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    // Row 0: title
    let header_y = area.y;
    let clipped_title = truncate_to_width("Export to", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    // Reserve bottom row for key hints.
    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let avail_h = rem_after_header.saturating_sub(hint_rows);

    // Pre-wrap non-selectable problem lines shown in muted style below the selectable items.
    let mut wrapped_problems: Vec<String> = Vec::new();
    let problem_w = width.saturating_sub(2).max(1);
    for problem in picker.problems() {
        for line in wrap_text(problem, problem_w) {
            wrapped_problems.push(format!("  {line}"));
        }
    }

    // Ensure at least 1 row for selectable items; allocate remaining space to problems below.
    let min_list_h = (picker.items().len().min(avail_h as usize)).max(1) as u16;
    let max_problem_block = avail_h.saturating_sub(min_list_h.min(avail_h));
    let (problem_spacer, problem_rows) = if wrapped_problems.is_empty() || max_problem_block == 0 {
        (0u16, 0u16)
    } else if max_problem_block >= 2 {
        let rows = (wrapped_problems.len() as u16).min(max_problem_block.saturating_sub(1));
        (1u16, rows)
    } else {
        (0u16, 1u16)
    };

    let list_h_u16 = avail_h
        .saturating_sub(problem_spacer)
        .saturating_sub(problem_rows);
    let list_y = header_y.saturating_add(1);
    let list_h = usize::from(list_h_u16);
    let total = picker.items().len();
    let scroll_top = picker.sync_scroll(list_h);
    let selected = picker.selected();

    for (row_offset, dest) in picker
        .items()
        .iter()
        .skip(scroll_top)
        .take(list_h)
        .enumerate()
    {
        let idx = scroll_top + row_offset;
        let y = list_y.saturating_add(row_offset as u16);
        let style = if idx == selected { primary_bold } else { body };
        let spans: StyledSpanLine = vec![("  ".to_string(), muted), (dest.label.clone(), style)];
        render_span_line_clipped(area.x, y, width, &spans, buf);
        hit_map.push(
            Rect::new(area.x, y, area.width, 1),
            HitTarget::PickerRow(idx),
        );
    }

    if total > list_h {
        if let Some(sb) = sb_area {
            let max_scroll = total.saturating_sub(list_h);
            let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                .viewport_content_length(list_h)
                .position(scroll_top.min(max_scroll));
            let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(None)
                .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                .thumb_style(theme.rule());
            StatefulWidget::render(
                scrollbar,
                Rect::new(sb.x, list_y, 1, list_h_u16),
                buf,
                &mut sb_state,
            );
        }
    }

    if problem_rows > 0 {
        let rendered_list_rows = (total.min(list_h)) as u16;
        let mut py = list_y
            .saturating_add(rendered_list_rows)
            .saturating_add(problem_spacer);
        let max_py = if hint_rows > 0 {
            hint_y
        } else {
            area.y.saturating_add(area.height)
        };
        for line in wrapped_problems.iter().take(usize::from(problem_rows)) {
            if py >= max_py {
                break;
            }
            let clipped = truncate_to_width(line, width);
            buf.set_stringn(area.x, py, &clipped, width, muted);
            py = py.saturating_add(1);
        }
    }

    if hint_rows > 0 {
        let hint_spans: HitSpanLine = vec![
            ("↑".to_string(), body, Some(HitTarget::Key(KeyCode::Up))),
            ("↓".to_string(), body, Some(HitTarget::Key(KeyCode::Down))),
            (" Select   ".to_string(), muted, None),
            (
                "Enter".to_string(),
                body,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            (
                " OK".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            ("   ".to_string(), muted, None),
            ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
            (
                " Close".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Esc)),
            ),
        ];
        render_span_line_clipped_with_hits(area.x, hint_y, width, &hint_spans, hit_map, buf);
    }
}

/// Renders the small Settings `Review` action menu (`Check now` / `Off`) inside `area` (R-19).
pub fn render_review_menu(
    area: Rect,
    menu: &ReviewMenuState,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    let header_y = area.y;
    let clipped_title = truncate_to_width("Review", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let list_h = usize::from(rem_after_header.saturating_sub(hint_rows));
    let list_y = header_y.saturating_add(1);
    let selected = menu.selected();

    for (idx, item) in menu.items().iter().take(list_h).enumerate() {
        let y = list_y.saturating_add(idx as u16);
        let style = if idx == selected { primary_bold } else { body };
        let spans: StyledSpanLine =
            vec![("  ".to_string(), muted), (item.label().to_string(), style)];
        render_span_line_clipped(area.x, y, width, &spans, buf);
        hit_map.push(
            Rect::new(area.x, y, area.width, 1),
            HitTarget::PickerRow(idx),
        );
    }

    if hint_rows > 0 {
        let hint_spans: HitSpanLine = vec![
            ("↑".to_string(), body, Some(HitTarget::Key(KeyCode::Up))),
            ("↓".to_string(), body, Some(HitTarget::Key(KeyCode::Down))),
            (" Select   ".to_string(), muted, None),
            (
                "Enter".to_string(),
                body,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            (
                " OK".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            ("   ".to_string(), muted, None),
            ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
            (
                " Close".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Esc)),
            ),
        ];
        render_span_line_clipped_with_hits(area.x, hint_y, width, &hint_spans, hit_map, buf);
    }
}

/// Renders the Notion `Review database` picker (`review-plan` R-19, RV-10) inside `area`.
pub fn render_review_db_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ReviewDbPickerState,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    let header_y = area.y;
    let clipped_title = truncate_to_width("Review database", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let avail_h = rem_after_header.saturating_sub(hint_rows);

    // Pre-wrap RV-10 note (when any DB is invalid) and any discovery problems in muted text.
    let mut wrapped_notes: Vec<String> = Vec::new();
    let note_w = width.saturating_sub(2).max(1);
    if picker.has_invalid_items() {
        for line in wrap_text(REVIEW_DB_INVALID_REASON, note_w) {
            wrapped_notes.push(format!("  {line}"));
        }
    }
    for problem in picker.problems() {
        for line in wrap_text(problem, note_w) {
            wrapped_notes.push(format!("  {line}"));
        }
    }

    let item_count = picker.items().len();
    // Reserve room for RV-10 / discovery notes even when the database list scrolls.
    let min_list_h = (item_count.clamp(1, 3) as u16).min(avail_h);
    let max_note_block = avail_h.saturating_sub(min_list_h);
    let (note_spacer, note_rows) = if wrapped_notes.is_empty() || max_note_block == 0 {
        (0u16, 0u16)
    } else if max_note_block >= 2 {
        let rows = (wrapped_notes.len() as u16).min(max_note_block.saturating_sub(1));
        (1u16, rows)
    } else {
        (0u16, 1u16)
    };

    let list_h_u16 = avail_h
        .saturating_sub(note_spacer)
        .saturating_sub(note_rows);
    let list_y = header_y.saturating_add(1);
    let list_h = usize::from(list_h_u16);
    let scroll_top = picker.sync_scroll(list_h);
    let selected = picker.selected();

    let rendered_list_rows = if item_count == 0 {
        if list_h > 0 {
            let empty_msg = truncate_to_width("  No Notion databases found", width);
            buf.set_stringn(area.x, list_y, &empty_msg, width, muted);
            1u16
        } else {
            0u16
        }
    } else {
        for (row_offset, db) in picker
            .items()
            .iter()
            .skip(scroll_top)
            .take(list_h)
            .enumerate()
        {
            let idx = scroll_top + row_offset;
            let y = list_y.saturating_add(row_offset as u16);
            let style = if !db.valid {
                muted
            } else if selected == Some(idx) {
                primary_bold
            } else {
                body
            };
            let label = if db.title.trim().is_empty() {
                db.id.clone()
            } else {
                db.title.clone()
            };
            let spans: StyledSpanLine = vec![("  ".to_string(), muted), (label, style)];
            render_span_line_clipped(area.x, y, width, &spans, buf);
            hit_map.push(
                Rect::new(area.x, y, area.width, 1),
                HitTarget::PickerRow(idx),
            );
        }

        if item_count > list_h {
            if let Some(sb) = sb_area {
                let max_scroll = item_count.saturating_sub(list_h);
                let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                    .viewport_content_length(list_h)
                    .position(scroll_top.min(max_scroll));
                let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .track_symbol(None)
                    .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                    .thumb_style(theme.rule());
                StatefulWidget::render(
                    scrollbar,
                    Rect::new(sb.x, list_y, 1, list_h_u16),
                    buf,
                    &mut sb_state,
                );
            }
        }
        (item_count.min(list_h)) as u16
    };

    if note_rows > 0 {
        let mut py = list_y
            .saturating_add(rendered_list_rows)
            .saturating_add(note_spacer);
        let max_py = if hint_rows > 0 {
            hint_y
        } else {
            area.y.saturating_add(area.height)
        };
        for line in wrapped_notes.iter().take(usize::from(note_rows)) {
            if py >= max_py {
                break;
            }
            let clipped = truncate_to_width(line, width);
            buf.set_stringn(area.x, py, &clipped, width, muted);
            py = py.saturating_add(1);
        }
    }

    if hint_rows > 0 {
        let hint_spans: HitSpanLine = vec![
            ("↑".to_string(), body, Some(HitTarget::Key(KeyCode::Up))),
            ("↓".to_string(), body, Some(HitTarget::Key(KeyCode::Down))),
            (" Select   ".to_string(), muted, None),
            (
                "Enter".to_string(),
                body,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            (
                " OK".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            ("   ".to_string(), muted, None),
            ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
            (
                " Close".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Esc)),
            ),
        ];
        render_span_line_clipped_with_hits(area.x, hint_y, width, &hint_spans, hit_map, buf);
    }
}

/// Renders the Settings tab content (`onboard-plan` U-4, `notes-plan` N-U5/N-U6, `review-plan` R-19) inside the frame content area.
#[allow(clippy::too_many_arguments)]
pub fn render_settings_tab_content(
    text_area: Rect,
    sb_area: Rect,
    settings_tab: &mut SettingsTabState,
    status: &SettingsStatus,
    languages: &LanguageStatus,
    app_version: &str,
    exe_path_display: &str,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    let width = usize::from(text_area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();

    // Full-pane sub-views: API key input, onboarding-style model picker, Notes model picker/loader,
    // and Export destination picker/loader.
    match &mut settings_tab.sub_view {
        SettingsSubView::KeyInput(input) => {
            let mut y = text_area.y;
            let end_y = text_area.y.saturating_add(text_area.height);
            if y < end_y {
                let clipped = truncate_to_width("Change API key", width);
                buf.set_stringn(text_area.x, y, &clipped, width, primary_bold);
                y = y.saturating_add(2);
            }
            for wrapped in wrap_text(
                "OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA",
                width,
            ) {
                if y < end_y {
                    buf.set_stringn(text_area.x, y, &wrapped, width, muted);
                    y = y.saturating_add(1);
                }
            }
            y = y.saturating_add(1);
            if y < end_y {
                let rem_h = end_y.saturating_sub(y).saturating_sub(2).max(1);
                let consumed = render_key_input_rows(
                    Rect::new(text_area.x, y, text_area.width, rem_h),
                    input,
                    theme,
                    throbber_state,
                    buf,
                );
                y = y.saturating_add(consumed).saturating_add(1);
            }
            if y < end_y {
                let hint_y = end_y.saturating_sub(1);
                let hints: HitSpanLine = vec![
                    (
                        "Enter".to_string(),
                        body,
                        Some(HitTarget::Key(KeyCode::Enter)),
                    ),
                    (
                        " OK".to_string(),
                        muted,
                        Some(HitTarget::Key(KeyCode::Enter)),
                    ),
                    ("   ".to_string(), muted, None),
                    ("←".to_string(), body, Some(HitTarget::Key(KeyCode::Left))),
                    ("→".to_string(), body, Some(HitTarget::Key(KeyCode::Right))),
                    (" Provider   ".to_string(), muted, None),
                    ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
                    (
                        " Cancel".to_string(),
                        muted,
                        Some(HitTarget::Key(KeyCode::Esc)),
                    ),
                ];
                render_span_line_clipped_with_hits(
                    text_area.x,
                    hint_y,
                    width,
                    &hints,
                    hit_map,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::ModelPicker(picker)
            if picker.probe_both_then_apply() || picker.purpose() == ModelPurpose::Notes =>
        {
            render_model_picker(
                text_area,
                Some(sb_area),
                picker,
                true,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
            return;
        }
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Notes,
        } => {
            let clipped = truncate_to_width("Notes model", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading models…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::LoadingDestinations => {
            let clipped = truncate_to_width("Export to", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading destinations…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::DestinationPicker(picker) => {
            render_destination_picker(text_area, Some(sb_area), picker, theme, hit_map, buf);
            return;
        }
        SettingsSubView::ReviewMenu(menu) => {
            render_review_menu(text_area, menu, theme, hit_map, buf);
            return;
        }
        SettingsSubView::LoadingReviewDatabases { .. } => {
            let clipped = truncate_to_width("Review database", width);
            buf.set_stringn(text_area.x, text_area.y, &clipped, width, primary_bold);
            if text_area.height >= 2 {
                render_spinner_line(
                    text_area.x.saturating_add(2),
                    text_area.y.saturating_add(1),
                    width.saturating_sub(2),
                    "Loading databases…",
                    theme,
                    throbber_state,
                    buf,
                );
            }
            return;
        }
        SettingsSubView::ReviewDbPicker(picker) => {
            render_review_db_picker(text_area, Some(sb_area), picker, theme, hit_map, buf);
            return;
        }
        _ => {}
    }

    let selected = settings_tab.selected_row;
    let end_y = text_area.y.saturating_add(text_area.height);

    // Reserve 1 bottom row for alert / delete confirm if present.
    let bottom_notice: Option<(String, Style)> = if settings_tab.pending_key_remove.is_some() {
        Some((KEY_REMOVE_CONFIRM_TEXT.to_string(), muted))
    } else {
        settings_tab.alert.as_ref().map(|alert| {
            (
                alert.text.clone(),
                if alert.is_error { danger } else { muted },
            )
        })
    };

    let content_end_y = if let Some((ref msg, style)) = bottom_notice {
        if end_y > text_area.y {
            let notice_y = end_y.saturating_sub(1);
            let clipped = truncate_to_width(msg, width);
            buf.set_stringn(text_area.x, notice_y, &clipped, width, style);
            notice_y
        } else {
            end_y
        }
    } else {
        end_y
    };

    let row_val_style = |row: SettingsRow| -> Style {
        if row == selected {
            primary_bold
        } else {
            body
        }
    };

    // Preserve existing inline expansion directly under Translation model / Reply model.
    let expand_under_translate = matches!(
        &settings_tab.sub_view,
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Translate
        } | SettingsSubView::ModelPicker(ModelPickerState {
            purpose: ModelPurpose::Translate,
            ..
        })
    );
    let expand_under_reply = matches!(
        &settings_tab.sub_view,
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Reply
        } | SettingsSubView::ModelPicker(ModelPickerState {
            purpose: ModelPurpose::Reply,
            ..
        })
    );

    if expand_under_translate || expand_under_reply {
        let mut y = text_area.y;
        if y < content_end_y {
            buf.set_stringn(text_area.x, y, "API", width, muted);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let mut spans: StyledSpanLine = vec![
                ("  Provider            ".to_string(), muted),
                (
                    status.provider.label().to_string(),
                    row_val_style(SettingsRow::Provider),
                ),
            ];
            if status.provider == Provider::Custom && !status.base_url.is_empty() {
                spans.push((format!("   {}", status.base_url), muted));
            }
            render_span_line_clipped(text_area.x, y, width, &spans, buf);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let key_spans =
                build_key_row_spans(status, selected, row_val_style, primary_bold, muted);
            render_span_line_clipped(text_area.x, y, width, &key_spans, buf);
            y = y.saturating_add(1);
        }
        if y < content_end_y {
            let translate_spans =
                build_translate_model_spans(status, settings_tab, row_val_style, muted);
            render_span_line_clipped(text_area.x, y, width, &translate_spans, buf);
            y = y.saturating_add(1);
        }
        if expand_under_translate && y < content_end_y {
            render_inline_model_subview(
                text_area,
                sb_area,
                y,
                content_end_y,
                &mut settings_tab.sub_view,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
            return;
        }
        if y < content_end_y {
            let reply_spans = build_reply_model_spans(status, settings_tab, row_val_style, muted);
            render_span_line_clipped(text_area.x, y, width, &reply_spans, buf);
            y = y.saturating_add(1);
        }
        if expand_under_reply && y < content_end_y {
            render_inline_model_subview(
                text_area,
                sb_area,
                y,
                content_end_y,
                &mut settings_tab.sub_view,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
        }
        return;
    }

    // Build virtual overview lines for scrollable rendering (fits all rows at 80x24 and scrolls at 52x16, N-U6).
    enum OverviewLine {
        Plain(StyledSpanLine),
        SettingsRow(SettingsRow, StyledSpanLine),
        HitSpans(HitSpanLine),
    }

    let is_overview = matches!(settings_tab.sub_view, SettingsSubView::Overview);
    let mut lines: Vec<OverviewLine> = Vec::with_capacity(18);
    let mut selected_line_idx: usize = 0;
    let mut selected_section_idx: usize = 0;

    // Section: API
    let api_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("API".to_string(), muted)]));

    if selected == SettingsRow::Provider {
        selected_line_idx = lines.len();
        selected_section_idx = api_section_idx;
    }
    let mut provider_spans: StyledSpanLine = vec![
        ("  Provider            ".to_string(), muted),
        (
            status.provider.label().to_string(),
            row_val_style(SettingsRow::Provider),
        ),
    ];
    if status.provider == Provider::Custom && !status.base_url.is_empty() {
        provider_spans.push((format!("   {}", status.base_url), muted));
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::Provider,
        provider_spans,
    ));

    if selected == SettingsRow::Key {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::Key,
        build_key_row_spans(status, selected, row_val_style, primary_bold, muted),
    ));

    if selected == SettingsRow::TranslateModel {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::TranslateModel,
        build_translate_model_spans(status, settings_tab, row_val_style, muted),
    ));

    if selected == SettingsRow::ReplyModel {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::ReplyModel,
        build_reply_model_spans(status, settings_tab, row_val_style, muted),
    ));

    // Blank spacer before Language section
    lines.push(OverviewLine::Plain(Vec::new()));

    // Section: Language
    let lang_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("Language".to_string(), muted)]));

    if selected == SettingsRow::CaptionLocale {
        selected_line_idx = lines.len();
        selected_section_idx = lang_section_idx;
    }
    {
        let editing_caption = matches!(
            settings_tab.sub_view,
            SettingsSubView::LangEdit {
                row: LangPanelRow::Caption,
                ..
            }
        );
        let caption_text = if let SettingsSubView::LangEdit {
            row: LangPanelRow::Caption,
            selected_caption,
            ..
        } = settings_tab.sub_view
        {
            selected_caption
                .map(CaptionLocale::label)
                .unwrap_or("-")
                .to_string()
        } else {
            match &languages.caption {
                CaptionLocaleState::Set(loc) => loc.label().to_string(),
                CaptionLocaleState::Applying { to } => format!("{}…", to.label()),
                CaptionLocaleState::NeedsRestart { to } | CaptionLocaleState::Failed { to, .. } => {
                    to.label().to_string()
                }
                CaptionLocaleState::Unknown => "-".to_string(),
            }
        };
        if editing_caption {
            lines.push(OverviewLine::HitSpans(vec![
                ("  Caption language    ".to_string(), muted, None),
                ("← ".to_string(), muted, Some(HitTarget::Key(KeyCode::Left))),
                (
                    caption_text,
                    primary_bold,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
                (
                    " →".to_string(),
                    muted,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
            ]));
        } else {
            lines.push(OverviewLine::SettingsRow(
                SettingsRow::CaptionLocale,
                vec![
                    ("  Caption language    ".to_string(), muted),
                    (caption_text, row_val_style(SettingsRow::CaptionLocale)),
                ],
            ));
        }
    }

    if selected == SettingsRow::TargetLang {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    {
        let editing_target = matches!(
            settings_tab.sub_view,
            SettingsSubView::LangEdit {
                row: LangPanelRow::Target,
                ..
            }
        );
        let target_label = if let SettingsSubView::LangEdit {
            row: LangPanelRow::Target,
            selected_target,
            ..
        } = settings_tab.sub_view
        {
            selected_target.label()
        } else {
            languages.target.label()
        };
        if editing_target {
            lines.push(OverviewLine::HitSpans(vec![
                ("  Translate to        ".to_string(), muted, None),
                ("← ".to_string(), muted, Some(HitTarget::Key(KeyCode::Left))),
                (
                    target_label.to_string(),
                    primary_bold,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
                (
                    " →".to_string(),
                    muted,
                    Some(HitTarget::Key(KeyCode::Right)),
                ),
            ]));
        } else {
            lines.push(OverviewLine::SettingsRow(
                SettingsRow::TargetLang,
                vec![
                    ("  Translate to        ".to_string(), muted),
                    (
                        target_label.to_string(),
                        row_val_style(SettingsRow::TargetLang),
                    ),
                ],
            ));
        }
    }

    // Optional speech-pack note when editing caption locale with <= 1 installed packs
    if matches!(
        settings_tab.sub_view,
        SettingsSubView::LangEdit {
            row: LangPanelRow::Caption,
            ..
        }
    ) && languages.installed.len() <= 1
    {
        let wrap_w = width.saturating_sub(2).max(1);
        for line in wrap_text(
            "Other languages appear after you install their speech language pack in Windows Settings",
            wrap_w,
        ) {
            lines.push(OverviewLine::Plain(vec![(format!("  {line}"), muted)]));
        }
    }

    // Blank spacer before Notes section
    lines.push(OverviewLine::Plain(Vec::new()));

    // Section: Notes (N-C10, N-U5)
    let notes_section_idx = lines.len();
    lines.push(OverviewLine::Plain(vec![("Notes".to_string(), muted)]));

    if selected == SettingsRow::NotesEnabled {
        selected_line_idx = lines.len();
        selected_section_idx = notes_section_idx;
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesEnabled,
        vec![
            ("  Live notes          ".to_string(), muted),
            (
                if status.notes_enabled { "On" } else { "Off" }.to_string(),
                row_val_style(SettingsRow::NotesEnabled),
            ),
        ],
    ));

    if selected == SettingsRow::NotesModel {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    {
        let notes_model_display = if status.notes_model.trim().is_empty() {
            SAME_AS_TRANSLATION_LABEL.to_string()
        } else {
            status.notes_model.clone()
        };
        let mut spans: StyledSpanLine = vec![
            ("  Notes model         ".to_string(), muted),
            (notes_model_display, row_val_style(SettingsRow::NotesModel)),
        ];
        if !status.notes_model.trim().is_empty() {
            if let Some((ref model, ms)) = settings_tab.notes_probe {
                if model == &status.notes_model {
                    spans.push((format!("   {}", format_probe_seconds(ms)), muted));
                }
            }
        }
        lines.push(OverviewLine::SettingsRow(SettingsRow::NotesModel, spans));
    }

    if selected == SettingsRow::NotesExport {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesExport,
        vec![
            ("  Export to           ".to_string(), muted),
            (
                status.notes_export.label(),
                row_val_style(SettingsRow::NotesExport),
            ),
        ],
    ));

    if selected == SettingsRow::NotesReview {
        selected_line_idx = lines.len();
        selected_section_idx = lines.len();
    }
    lines.push(OverviewLine::SettingsRow(
        SettingsRow::NotesReview,
        vec![
            ("  Review              ".to_string(), muted),
            (
                format_review_setting_value(status.notes_review, &status.notes_export),
                row_val_style(SettingsRow::NotesReview),
            ),
        ],
    ));

    // Version / install path line: "rtt <ver> · C:\...\rtt.exe"
    let prefix = format!("rtt {app_version}");
    let version_line = if exe_path_display.is_empty() {
        prefix
    } else {
        let prefix_sep = format!("{prefix} · ");
        let prefix_w = display_width(&prefix_sep);
        if width > prefix_w {
            let clipped_path = middle_truncate_path(exe_path_display, width - prefix_w);
            format!("{prefix_sep}{clipped_path}")
        } else {
            truncate_to_width(&prefix, width)
        }
    };

    let avail_h = usize::from(content_end_y.saturating_sub(text_area.y));
    if avail_h == 0 {
        return;
    }

    // When everything fits comfortably (e.g. 80x24), place blank spacer + version line below Notes.
    // On tight viewports (e.g. 80x16, 52x16), pin the version line on the bottom row (when no
    // bottom alert is active) and scroll the settings rows above it so the selected row is visible.
    let viewport_h = if lines.len().saturating_add(2) <= avail_h {
        lines.push(OverviewLine::Plain(Vec::new()));
        lines.push(OverviewLine::Plain(vec![(version_line, muted)]));
        avail_h
    } else if bottom_notice.is_none() && avail_h >= 2 {
        let ver_y = content_end_y.saturating_sub(1);
        buf.set_stringn(text_area.x, ver_y, &version_line, width, muted);
        avail_h.saturating_sub(1)
    } else {
        avail_h
    };

    let total = lines.len();
    let max_scroll = total.saturating_sub(viewport_h);
    let mut scroll_top = settings_tab.overview_scroll_top.min(max_scroll);
    if selected_section_idx < scroll_top {
        scroll_top = selected_section_idx;
    }
    if selected_line_idx < scroll_top {
        scroll_top = selected_line_idx;
    } else if selected_line_idx >= scroll_top.saturating_add(viewport_h) {
        scroll_top = selected_line_idx
            .saturating_add(1)
            .saturating_sub(viewport_h);
    }
    scroll_top = scroll_top.min(max_scroll);
    settings_tab.overview_scroll_top = scroll_top;

    for (row_offset, line) in lines.iter().skip(scroll_top).take(viewport_h).enumerate() {
        let y = text_area.y.saturating_add(row_offset as u16);
        match line {
            OverviewLine::Plain(spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
            }
            OverviewLine::SettingsRow(row, spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped(text_area.x, y, width, spans, buf);
                }
                if is_overview {
                    hit_map.push(
                        Rect::new(text_area.x, y, text_area.width, 1),
                        HitTarget::SettingsRow(row.index()),
                    );
                }
            }
            OverviewLine::HitSpans(spans) => {
                if !spans.is_empty() {
                    render_span_line_clipped_with_hits(text_area.x, y, width, spans, hit_map, buf);
                }
            }
        }
    }

    if total > viewport_h {
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(viewport_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(theme.rule());
        StatefulWidget::render(
            scrollbar,
            Rect::new(sb_area.x, text_area.y, 1, viewport_h as u16),
            buf,
            &mut sb_state,
        );
    }
}

fn build_key_row_spans(
    status: &SettingsStatus,
    selected: SettingsRow,
    row_val_style: impl Fn(SettingsRow) -> Style,
    primary_bold: Style,
    muted: Style,
) -> StyledSpanLine {
    let key_style = row_val_style(SettingsRow::Key);
    match &status.key {
        Some(hint) => {
            let origin_label = match hint.origin {
                KeyOrigin::Stored => "Credential Manager",
                KeyOrigin::EnvVar => "Environment variable OPENAI_API_KEY",
            };
            vec![
                ("  Key                 ".to_string(), muted),
                (format!("…{}", hint.last4), key_style),
                (format!("   {origin_label}"), muted),
            ]
        }
        None => vec![
            ("  Key                 ".to_string(), muted),
            (
                "None".to_string(),
                if selected == SettingsRow::Key {
                    primary_bold
                } else {
                    muted
                },
            ),
        ],
    }
}

fn build_translate_model_spans(
    status: &SettingsStatus,
    settings_tab: &SettingsTabState,
    row_val_style: impl Fn(SettingsRow) -> Style,
    muted: Style,
) -> StyledSpanLine {
    let mut spans: StyledSpanLine = vec![
        ("  Translation model   ".to_string(), muted),
        (
            status.translate_model.clone(),
            row_val_style(SettingsRow::TranslateModel),
        ),
    ];
    if let Some((ref model, ms)) = settings_tab.translate_probe {
        if model == &status.translate_model {
            spans.push((format!("   {}", format_probe_seconds(ms)), muted));
        }
    }
    spans
}

fn build_reply_model_spans(
    status: &SettingsStatus,
    settings_tab: &SettingsTabState,
    row_val_style: impl Fn(SettingsRow) -> Style,
    muted: Style,
) -> StyledSpanLine {
    let mut spans: StyledSpanLine = vec![
        ("  Reply model         ".to_string(), muted),
        (
            status.reply_model.clone(),
            row_val_style(SettingsRow::ReplyModel),
        ),
    ];
    if let Some((ref model, ms)) = settings_tab.reply_probe {
        if model == &status.reply_model {
            spans.push((format!("   {}", format_probe_seconds(ms)), muted));
        }
    }
    spans
}

#[allow(clippy::too_many_arguments)]
fn render_inline_model_subview(
    text_area: Rect,
    sb_area: Rect,
    y: u16,
    content_end_y: u16,
    sub_view: &mut SettingsSubView,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    match sub_view {
        SettingsSubView::LoadingModels { .. } => {
            render_spinner_line(
                text_area.x.saturating_add(2),
                y,
                width.saturating_sub(2),
                "Loading models…",
                theme,
                throbber_state,
                buf,
            );
        }
        SettingsSubView::ModelPicker(picker) => {
            let rem_h = content_end_y.saturating_sub(y);
            render_model_picker(
                Rect::new(text_area.x, y, text_area.width, rem_h),
                Some(sb_area),
                picker,
                true,
                theme,
                throbber_state,
                hit_map,
                buf,
            );
        }
        _ => {}
    }
}
