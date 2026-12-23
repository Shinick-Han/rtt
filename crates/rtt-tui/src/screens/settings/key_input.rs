//! API key input state machine and row renderer (`onboard-plan` U-2).

use std::fmt;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use rtt_core::{Provider, SecretText};
use rtt_session_core::SettingsCommand;
use throbber_widgets_tui::ThrobberState;

use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::render::{render_spinner_line, StyledSpanLine};
use crate::screens::settings::{ALL_PROVIDERS, NON_ASCII_KEY_HINT};
use crate::theme::Theme;
use crate::wrap::{render_span_line_clipped, truncate_to_width};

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

    /// Creates an API key input state pre-selected to `provider` (used after choosing a provider
    /// from the Settings `Provider` dropdown, `setpop-plan` 3.3).
    #[must_use]
    pub fn with_provider(provider: Provider) -> Self {
        Self {
            selected_provider: Some(provider),
            provider_picker_open: true,
            ..Self::new()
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
        if let Some(binding) = keymap::lookup(KeyContext::SettingsKeyInput, &key) {
            if let Action::Settings(action) = binding.action {
                return self.perform_action(action);
            }
        }
        self.handle_char_key(key)
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on the API key input state.
    pub(crate) fn perform_action(&mut self, action: SettingsAction) -> (bool, KeyInputAction) {
        if action == SettingsAction::Cancel {
            self.busy = false;
            return (true, KeyInputAction::Cancel);
        }
        if self.busy {
            return (false, KeyInputAction::None);
        }

        match action {
            SettingsAction::ClearInput => {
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
                (changed, KeyInputAction::None)
            }
            SettingsAction::Backspace => {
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
            SettingsAction::PrevValue => {
                if self.focus == KeyInputFocus::BaseUrl {
                    return (false, KeyInputAction::None);
                }
                self.cycle_provider(false);
                (true, KeyInputAction::None)
            }
            SettingsAction::NextValue => {
                if self.focus == KeyInputFocus::BaseUrl {
                    return (false, KeyInputAction::None);
                }
                self.cycle_provider(true);
                (true, KeyInputAction::None)
            }
            SettingsAction::MoveDown => {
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
            SettingsAction::MoveUp => {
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
            SettingsAction::Confirm => self.handle_enter(),
            _ => (false, KeyInputAction::None),
        }
    }

    /// Handles free-text character typing (K-4 fallback outside keymap bindings).
    pub(crate) fn handle_char_key(&mut self, key: KeyEvent) -> (bool, KeyInputAction) {
        if self.busy {
            return (false, KeyInputAction::None);
        }
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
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

/// Masked single-field input for the Soniox API key: the key line of [`KeyInputState`] without
/// its LLM provider selection.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SonioxKeyInputState(KeyInputState);

impl fmt::Debug for SonioxKeyInputState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SonioxKeyInputState([REDACTED])")
    }
}

impl SonioxKeyInputState {
    pub(crate) fn key_line(&self) -> &KeyInputState {
        &self.0
    }

    /// Handles a bracketed paste, dropping non-ASCII and control characters.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        self.edit(|input| input.handle_paste(text))
    }

    pub(crate) fn handle_char_key(&mut self, key: KeyEvent) -> bool {
        self.edit(|input| input.handle_char_key(key).0)
    }

    /// Performs `Backspace` or `ClearInput`.
    pub(crate) fn perform_edit(&mut self, action: SettingsAction) -> bool {
        self.edit(|input| input.perform_action(action).0)
    }

    /// Returns the entered key, or shows an error when there is none.
    pub(crate) fn submit(&mut self) -> Option<SecretText> {
        let key = SecretText::new(self.0.raw_key.clone());
        if key.is_none() {
            self.0.set_error("Paste an API key.".to_string());
        }
        key
    }

    fn edit(&mut self, change: impl FnOnce(&mut KeyInputState) -> bool) -> bool {
        let changed = change(&mut self.0);
        // An LLM provider guessed from the key prefix means nothing here.
        self.0.detected_provider = None;
        changed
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
