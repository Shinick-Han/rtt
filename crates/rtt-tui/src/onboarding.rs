//! First-run onboarding state machine, injectable Live Captions availability/consent traits,
//! and frameless TestBackend renderer (`onboard-plan` 2.2, 4.6 L-5, 4.8 U-1..U-3, U-7).

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::StatefulWidget;
use ratatui::Frame;
use rtt_core::ModelPurpose;
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session_core::{SettingsCommand, SettingsTask, SettingsUpdate};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::chrome::ctx::RenderCtx;
use crate::hit::{HitMap, HitTarget, MouseInput, MouseTracker, WHEEL_STEP};
use crate::screens::settings::model_picker::render_model_picker_with_ctx;
use crate::screens::settings::{
    render_key_input_rows, KeyInputAction, KeyInputState, ModelPickerAction, ModelPickerState,
    ModelPickerUpdateResult,
};
use crate::state::SPINNER_TICK_INTERVAL;
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width, wrap_text};

/// Notice displayed and forwarded to runtime when Windows Live Captions is absent (`onboard-plan` L-5).
pub const MISSING_LIVE_CAPTIONS_NOTICE: &str =
    "Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later). Only recording and playback work.";

/// Polling interval for [`ConsentSession::poll`] (500ms, `onboard-plan` L-2).
pub const CONSENT_POLL_INTERVAL: Duration = Duration::from_millis(500);

pub use rtt_runtime::app::{ConsentSession, FirstRunCaptions, SystemFirstRunCaptions};

/// Final outcome once the first-run sequence finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstRunOutcome {
    /// User pressed `Ctrl+C` during first-run; exit without starting the runtime.
    Quit,
    /// Proceed to start the runtime and enter the Live screen.
    Proceed {
        /// `true` when Live Captions is missing or the user skipped consent with `Esc`.
        record_only: bool,
        /// Startup notices to pass into `AssemblyConfig::startup_notices` (e.g. L-5).
        startup_notices: Vec<String>,
    },
}

/// Active screen within [`OnboardingState`] (`onboard-plan` 2.2, U-1).
#[derive(Debug, Clone, PartialEq)]
pub enum OnboardingStep {
    /// Step 1a: Windows Live Captions is missing on this machine.
    LiveCaptionsMissing,
    /// Step 1b: Waiting for user consent and speech model download in Live Captions.
    LiveCaptionsConsent {
        /// Latest progress reported by [`ConsentSession::poll`].
        progress: ConsentProgress,
        /// Instant when the consent step began (for `0:42` elapsed display).
        started_at: Instant,
        /// Elapsed duration since `started_at`.
        elapsed: Duration,
        /// Error message if launching Live Captions failed.
        error: Option<String>,
    },
    /// Step 2a: API key entry and provider detection (U-1, U-2).
    ApiKey(KeyInputState),
    /// Step 2b: Translation/reply model selection after key confirmation (U-1, U-3).
    ModelSelect(ModelPickerState),
    /// Onboarding completed; ready to proceed or quit.
    Done(FirstRunOutcome),
}

/// Side effect emitted by [`OnboardingState`] for the outer loop to execute.
#[derive(Debug, Clone, PartialEq)]
pub enum OnboardingAction {
    /// No external action needed.
    None,
    /// Start (or restart) [`FirstRunCaptions::start_consent`].
    StartConsent,
    /// Call [`ConsentSession::finish`] on the active consent helper, if any.
    FinishConsent,
    /// Send a [`SettingsCommand`] to [`rtt_session_core::SettingsBackend`].
    Settings(SettingsCommand),
    /// Finish any active consent helper and terminate onboarding with [`FirstRunOutcome::Quit`].
    Quit,
}

/// Pure state machine driving the first-run onboarding screens (`onboard-plan` U-1..U-3, U-7).
#[derive(Debug)]
pub struct OnboardingState {
    theme: Theme,
    step: OnboardingStep,
    needs_key: bool,
    record_only: bool,
    startup_notices: Vec<String>,
    throbber_state: ThrobberState,
    next_spinner_tick: Option<Instant>,
    next_consent_poll: Option<Instant>,
    mouse_enabled: bool,
    hit_map: HitMap,
    mouse_tracker: MouseTracker,
}

impl OnboardingState {
    /// Constructs the initial onboarding state from Live Captions availability and key presence.
    ///
    /// When `availability == LiveCaptionsAvailability::Ready` and `has_key == true`,
    /// immediately starts in [`OnboardingStep::Done`] so no first-run screen is shown.
    #[must_use]
    pub fn new(
        availability: LiveCaptionsAvailability,
        has_key: bool,
        theme: Theme,
        now: Instant,
    ) -> Self {
        let needs_key = !has_key;
        let (step, next_spinner_tick, next_consent_poll) = match availability {
            LiveCaptionsAvailability::Ready => {
                if needs_key {
                    (OnboardingStep::ApiKey(KeyInputState::new()), None, None)
                } else {
                    (
                        OnboardingStep::Done(FirstRunOutcome::Proceed {
                            record_only: false,
                            startup_notices: Vec::new(),
                        }),
                        None,
                        None,
                    )
                }
            }
            LiveCaptionsAvailability::Missing => (OnboardingStep::LiveCaptionsMissing, None, None),
            LiveCaptionsAvailability::NeedsConsent => (
                OnboardingStep::LiveCaptionsConsent {
                    progress: ConsentProgress::WaitingForUser,
                    started_at: now,
                    elapsed: Duration::ZERO,
                    error: None,
                },
                Some(now + SPINNER_TICK_INTERVAL),
                Some(now + CONSENT_POLL_INTERVAL),
            ),
        };

        Self {
            theme,
            step,
            needs_key,
            record_only: false,
            startup_notices: Vec::new(),
            throbber_state: ThrobberState::default(),
            next_spinner_tick,
            next_consent_poll,
            mouse_enabled: true,
            hit_map: HitMap::new(),
            mouse_tracker: MouseTracker::new(),
        }
    }

    /// Returns the resolved color theme.
    #[must_use]
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Returns the current onboarding step.
    #[must_use]
    pub fn step(&self) -> &OnboardingStep {
        &self.step
    }

    /// Returns `Some(&FirstRunOutcome)` once onboarding has reached [`OnboardingStep::Done`].
    #[must_use]
    pub fn outcome(&self) -> Option<&FirstRunOutcome> {
        match &self.step {
            OnboardingStep::Done(outcome) => Some(outcome),
            _ => None,
        }
    }

    /// Returns `true` when onboarding requires at least one screen before starting the runtime.
    #[must_use]
    pub fn needs_ui(&self) -> bool {
        !matches!(self.step, OnboardingStep::Done(_))
    }

    /// Returns `true` when the active step requires [`FirstRunCaptions::start_consent`] on entry.
    #[must_use]
    pub fn wants_initial_consent_start(&self) -> bool {
        matches!(self.step, OnboardingStep::LiveCaptionsConsent { .. })
    }

    /// Returns the mutable spinner state for rendering.
    pub fn throbber_state_mut(&mut self) -> &mut ThrobberState {
        &mut self.throbber_state
    }

    /// Returns a shared reference to the current frame's [`HitMap`].
    #[must_use]
    pub fn hit_map(&self) -> &HitMap {
        &self.hit_map
    }

    /// Returns a mutable reference to the current frame's [`HitMap`] for renderers to populate.
    pub fn hit_map_mut(&mut self) -> &mut HitMap {
        &mut self.hit_map
    }

    /// Returns whether mouse input is enabled (`tui.json` `mouse`, M-10).
    #[must_use]
    pub fn mouse_enabled(&self) -> bool {
        self.mouse_enabled
    }

    /// Sets whether mouse input is enabled (`tui.json` `mouse`, M-10).
    pub fn set_mouse_enabled(&mut self, enabled: bool) {
        self.mouse_enabled = enabled;
        if !enabled {
            self.hit_map.clear();
            self.mouse_tracker.reset();
        }
    }

    /// Returns `true` when terminal mouse capture should be active (M-9, M-10).
    ///
    /// Disabled while on [`OnboardingStep::ApiKey`] so right-click paste works natively,
    /// when onboarding is done, or when `mouse_enabled` is `false`.
    #[must_use]
    pub fn wants_mouse_capture(&self) -> bool {
        self.mouse_enabled
            && !matches!(
                self.step,
                OnboardingStep::ApiKey(_) | OnboardingStep::Done(_)
            )
    }

    /// Handles a raw crossterm [`MouseEvent`] during first-run onboarding (`liveui-plan` 4.1, 5.2).
    ///
    /// Dispatches registered hint-bar `Key`/`KeyWith` buttons identically to [`Self::handle_key`],
    /// and supports click-to-select, double-click-to-choose, and wheel scrolling on model picker rows.
    pub fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) -> (bool, OnboardingAction) {
        if !self.mouse_enabled {
            return (false, OnboardingAction::None);
        }
        let Some(input) = self.mouse_tracker.classify(ev, &self.hit_map, now) else {
            return (false, OnboardingAction::None);
        };
        match input {
            MouseInput::Click {
                target: HitTarget::Key(code),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::Key(code),
                ..
            } => self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now),
            MouseInput::Click {
                target: HitTarget::KeyWith(code, modifiers),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::KeyWith(code, modifiers),
                ..
            } => self.handle_key(KeyEvent::new(code, modifiers), now),
            MouseInput::Click {
                target: HitTarget::PickerRow(idx),
                ..
            } => match &mut self.step {
                OnboardingStep::ModelSelect(picker) => {
                    (picker.select_row(idx), OnboardingAction::None)
                }
                _ => (false, OnboardingAction::None),
            },
            MouseInput::DoubleClick {
                target: HitTarget::PickerRow(idx),
                ..
            } => {
                let sel_changed = match &mut self.step {
                    OnboardingStep::ModelSelect(picker)
                        if !picker.is_busy() && idx < picker.total_filtered_rows() =>
                    {
                        picker.select_row(idx)
                    }
                    _ => return (false, OnboardingAction::None),
                };
                let (enter_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || enter_changed, action)
            }
            MouseInput::Wheel {
                target: HitTarget::PickerRow(_),
                down,
            } => {
                if !matches!(self.step, OnboardingStep::ModelSelect(_)) {
                    return (false, OnboardingAction::None);
                }
                let code = if down { KeyCode::Down } else { KeyCode::Up };
                let key = KeyEvent::new(code, KeyModifiers::NONE);
                let mut changed = false;
                for _ in 0..WHEEL_STEP {
                    let (step_changed, _) = self.handle_key(key, now);
                    changed |= step_changed;
                }
                (changed, OnboardingAction::None)
            }
            _ => (false, OnboardingAction::None),
        }
    }

    /// Returns the earliest pending timer deadline (spinner tick or 500ms consent poll).
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        match (self.next_spinner_tick, self.next_consent_poll) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Records a failure returned by [`FirstRunCaptions::start_consent`].
    pub fn on_consent_start_error(&mut self, reason: String) {
        if let OnboardingStep::LiveCaptionsConsent {
            ref mut error,
            ref mut progress,
            ..
        } = self.step
        {
            *error = Some(reason);
            *progress = ConsentProgress::Closed;
            self.next_spinner_tick = None;
            self.next_consent_poll = None;
        }
    }

    /// Applies a progress update returned by [`ConsentSession::poll`].
    ///
    /// Returns `(changed, action)`. When [`ConsentProgress::Ready`] arrives, automatically
    /// finishes the consent helper and advances to Step 2 (API key) or completes onboarding.
    pub fn on_consent_progress(
        &mut self,
        progress: ConsentProgress,
        now: Instant,
    ) -> (bool, OnboardingAction) {
        let OnboardingStep::LiveCaptionsConsent {
            progress: ref mut cur_progress,
            started_at,
            ref mut elapsed,
            ref mut error,
        } = self.step
        else {
            return (false, OnboardingAction::None);
        };

        let next_elapsed = now.saturating_duration_since(started_at);
        let changed = *cur_progress != progress || *elapsed != next_elapsed;
        *cur_progress = progress;
        *elapsed = next_elapsed;

        match progress {
            ConsentProgress::WaitingForUser | ConsentProgress::Preparing => {
                *error = None;
                (changed, OnboardingAction::None)
            }
            ConsentProgress::Ready => {
                self.advance_after_captions();
                (true, OnboardingAction::FinishConsent)
            }
            ConsentProgress::Closed => {
                self.next_spinner_tick = None;
                self.next_consent_poll = None;
                (true, OnboardingAction::None)
            }
        }
    }

    /// Advances spinner animation and checks whether a 500ms consent poll is due.
    ///
    /// Returns `(redraw_needed, should_poll_consent)`.
    pub fn tick(&mut self, now: Instant) -> (bool, bool) {
        let mut changed = false;
        let mut should_poll_consent = false;

        let is_consent_waiting = matches!(
            self.step,
            OnboardingStep::LiveCaptionsConsent {
                progress: ConsentProgress::WaitingForUser | ConsentProgress::Preparing,
                error: None,
                ..
            }
        );

        if is_consent_waiting {
            if let OnboardingStep::LiveCaptionsConsent {
                started_at,
                ref mut elapsed,
                ..
            } = self.step
            {
                let next_elapsed = now.saturating_duration_since(started_at);
                if next_elapsed.as_secs() != elapsed.as_secs() {
                    *elapsed = next_elapsed;
                    changed = true;
                }
            }
            if let Some(deadline) = self.next_consent_poll {
                if now >= deadline {
                    should_poll_consent = true;
                    self.next_consent_poll = Some(now + CONSENT_POLL_INTERVAL);
                }
            }
        }

        let spinner_active = is_consent_waiting
            || matches!(&self.step, OnboardingStep::ApiKey(input) if input.is_busy())
            || matches!(&self.step, OnboardingStep::ModelSelect(picker) if picker.is_busy());

        if spinner_active {
            if let Some(deadline) = self.next_spinner_tick {
                if now >= deadline {
                    self.throbber_state.calc_next();
                    self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    changed = true;
                }
            } else {
                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            }
        } else {
            self.next_spinner_tick = None;
        }

        (changed, should_poll_consent)
    }

    /// Handles a bracketed paste event on the active onboarding screen.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        match &mut self.step {
            OnboardingStep::ApiKey(input) => input.handle_paste(text),
            OnboardingStep::ModelSelect(picker) => picker.handle_paste(text),
            _ => false,
        }
    }

    /// Handles a keyboard event during first-run steps (U-1, U-2, U-3, U-7).
    ///
    /// `Ctrl+C` always terminates onboarding cleanly; unrelated global shortcuts (`F2`, `F3`,
    /// `F4`, `F9`, `F10`, `Tab`, etc.) are ignored (U-7).
    pub fn handle_key(&mut self, key: KeyEvent, now: Instant) -> (bool, OnboardingAction) {
        let is_repeat_ok = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Backspace
        );
        if is_repeat_ok {
            if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                return (false, OnboardingAction::None);
            }
        } else if key.kind != KeyEventKind::Press {
            return (false, OnboardingAction::None);
        }

        // U-7: Ctrl+C always exits during first-run steps.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C'))
        {
            self.step = OnboardingStep::Done(FirstRunOutcome::Quit);
            self.next_spinner_tick = None;
            self.next_consent_poll = None;
            return (true, OnboardingAction::Quit);
        }

        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        match &mut self.step {
            OnboardingStep::LiveCaptionsMissing => match key.code {
                KeyCode::Enter | KeyCode::Esc if no_ctrl_alt => {
                    self.record_only = true;
                    if !self
                        .startup_notices
                        .iter()
                        .any(|n| n == MISSING_LIVE_CAPTIONS_NOTICE)
                    {
                        self.startup_notices
                            .push(MISSING_LIVE_CAPTIONS_NOTICE.to_string());
                    }
                    self.advance_after_captions();
                    (true, OnboardingAction::None)
                }
                _ => (false, OnboardingAction::None),
            },
            OnboardingStep::LiveCaptionsConsent {
                progress, error, ..
            } => match key.code {
                KeyCode::Esc if no_ctrl_alt => {
                    self.record_only = true;
                    self.advance_after_captions();
                    (true, OnboardingAction::FinishConsent)
                }
                KeyCode::Enter
                    if no_ctrl_alt && (*progress == ConsentProgress::Closed || error.is_some()) =>
                {
                    self.step = OnboardingStep::LiveCaptionsConsent {
                        progress: ConsentProgress::WaitingForUser,
                        started_at: now,
                        elapsed: Duration::ZERO,
                        error: None,
                    };
                    self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    self.next_consent_poll = Some(now + CONSENT_POLL_INTERVAL);
                    (true, OnboardingAction::StartConsent)
                }
                _ => (false, OnboardingAction::None),
            },
            OnboardingStep::ApiKey(input) => {
                let (changed, action) = input.handle_key(key);
                match action {
                    KeyInputAction::None => (changed, OnboardingAction::None),
                    KeyInputAction::Submit(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, OnboardingAction::Settings(cmd))
                    }
                    KeyInputAction::Cancel => {
                        // Esc: start without API key (transcribe/record only, U-1).
                        let was_busy = input.is_busy();
                        self.finish_proceed();
                        let next_action = if was_busy {
                            OnboardingAction::Settings(SettingsCommand::Cancel)
                        } else {
                            OnboardingAction::None
                        };
                        (true, next_action)
                    }
                }
            }
            OnboardingStep::ModelSelect(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    ModelPickerAction::None => (changed, OnboardingAction::None),
                    ModelPickerAction::Send(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, OnboardingAction::Settings(cmd))
                    }
                    ModelPickerAction::Cancel => {
                        // Esc returns to API key entry and cancels pending backend state.
                        self.step = OnboardingStep::ApiKey(KeyInputState::new());
                        self.next_spinner_tick = None;
                        (true, OnboardingAction::Settings(SettingsCommand::Cancel))
                    }
                }
            }
            OnboardingStep::Done(_) => (false, OnboardingAction::None),
        }
    }

    /// Applies a [`SettingsUpdate`] emitted by [`rtt_session_core::SettingsBackend`] during onboarding.
    pub fn apply_settings_update(
        &mut self,
        update: &SettingsUpdate,
        now: Instant,
    ) -> (bool, OnboardingAction) {
        match &mut self.step {
            OnboardingStep::ApiKey(input) => match update {
                SettingsUpdate::Busy(SettingsTask::Listing) => {
                    input.set_busy(true);
                    self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    (true, OnboardingAction::None)
                }
                SettingsUpdate::Models { chat, speech, .. } => {
                    let picker = ModelPickerState::new(
                        ModelPurpose::Translate,
                        true,
                        chat.clone(),
                        speech.len(),
                        None,
                    );
                    self.step = OnboardingStep::ModelSelect(picker);
                    self.next_spinner_tick = None;
                    (true, OnboardingAction::None)
                }
                SettingsUpdate::Failed {
                    task: SettingsTask::Listing,
                    reason,
                } => {
                    input.set_error(reason.clone());
                    self.next_spinner_tick = None;
                    (true, OnboardingAction::None)
                }
                _ => (false, OnboardingAction::None),
            },
            OnboardingStep::ModelSelect(picker) => {
                let (changed, result) = picker.apply_settings_update(update);
                match result {
                    ModelPickerUpdateResult::None => {
                        if !picker.is_busy() {
                            self.next_spinner_tick = None;
                        }
                        (changed, OnboardingAction::None)
                    }
                    ModelPickerUpdateResult::SendNext(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, OnboardingAction::Settings(cmd))
                    }
                    ModelPickerUpdateResult::Applied(_) => {
                        self.finish_proceed();
                        (true, OnboardingAction::None)
                    }
                }
            }
            _ => (false, OnboardingAction::None),
        }
    }

    fn advance_after_captions(&mut self) {
        self.next_spinner_tick = None;
        self.next_consent_poll = None;
        if self.needs_key {
            self.step = OnboardingStep::ApiKey(KeyInputState::new());
        } else {
            self.finish_proceed();
        }
    }

    fn finish_proceed(&mut self) {
        self.next_spinner_tick = None;
        self.next_consent_poll = None;
        self.step = OnboardingStep::Done(FirstRunOutcome::Proceed {
            record_only: self.record_only,
            startup_notices: self.startup_notices.clone(),
        });
    }
}

/// Formats elapsed wait time on the Live Captions consent screen (`0:42`, U-1).
#[must_use]
pub fn format_consent_elapsed(elapsed: Duration) -> String {
    let total_secs = elapsed.as_secs();
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

/// Renders the active first-run onboarding screen into `frame` (frameless, no background,
/// 1-cell left/right padding, title + description + interactive area + bottom key hint, U-1).
pub fn render_onboarding(frame: &mut Frame<'_>, state: &mut OnboardingState) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    render_onboarding_in_buffer(area, state, buf);
}

/// Buffer-level renderer backing [`render_onboarding`].
pub fn render_onboarding_in_buffer(area: Rect, state: &mut OnboardingState, buf: &mut Buffer) {
    state.hit_map.clear();
    if area.width <= 2 || area.height == 0 {
        return;
    }

    let theme = state.theme();
    let mouse_enabled = state.mouse_enabled;
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();

    let x = area.x.saturating_add(1);
    let w = area.width.saturating_sub(2);
    let width = usize::from(w);
    let top_y = if area.height >= 8 {
        area.y.saturating_add(1)
    } else {
        area.y
    };
    let bottom_y = area.y.saturating_add(area.height.saturating_sub(1));

    match &mut state.step {
        OnboardingStep::LiveCaptionsMissing => {
            let mut y = top_y;
            if y < bottom_y {
                buf.set_stringn(x, y, "Live Captions unavailable", width, primary_bold);
                y = y.saturating_add(2);
            }
            for line in [
                "Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later).",
                "Only recording and playback work.",
            ] {
                for wrapped in wrap_text(line, width) {
                    if y < bottom_y {
                        buf.set_stringn(x, y, &wrapped, width, body);
                        y = y.saturating_add(1);
                    }
                }
            }
            render_hint_spans(
                x,
                bottom_y,
                width,
                &[
                    ("Enter", body, Some(HitTarget::Key(KeyCode::Enter))),
                    (" Continue", muted, Some(HitTarget::Key(KeyCode::Enter))),
                ],
                &mut state.hit_map,
                buf,
            );
        }
        OnboardingStep::LiveCaptionsConsent {
            progress,
            elapsed,
            error,
            ..
        } => {
            let progress = *progress;
            let elapsed = *elapsed;
            let error_msg = error.clone();
            let mut y = top_y;

            if y < bottom_y {
                buf.set_stringn(x, y, "Live Captions setup", width, primary_bold);
                y = y.saturating_add(2);
            }
            for line in [
                "Accept the prompt in the Live Captions window to download speech files (internet required).",
                "Setup continues automatically when ready.",
            ] {
                for wrapped in wrap_text(line, width) {
                    if y < bottom_y {
                        buf.set_stringn(x, y, &wrapped, width, body);
                        y = y.saturating_add(1);
                    }
                }
            }
            y = y.saturating_add(1);

            if y < bottom_y {
                if let Some(ref err) = error_msg {
                    let clipped = truncate_to_width(err, width);
                    buf.set_stringn(x, y, &clipped, width, danger);
                } else if progress == ConsentProgress::Closed {
                    let msg = truncate_to_width(
                        "Live Captions window was closed. Press Enter to reopen or Esc to skip.",
                        width,
                    );
                    buf.set_stringn(x, y, &msg, width, danger);
                } else {
                    let status_text = match progress {
                        ConsentProgress::Preparing => "Downloading speech files",
                        _ => "Waiting for consent",
                    };
                    let label = format!("{status_text} · {}", format_consent_elapsed(elapsed));
                    let throbber = Throbber::default()
                        .style(muted)
                        .throbber_style(muted)
                        .throbber_set(BRAILLE_SIX)
                        .use_type(WhichUse::Spin);
                    let spin_w = width.min(2) as u16;
                    StatefulWidget::render(
                        throbber,
                        Rect::new(x, y, spin_w, 1),
                        buf,
                        &mut state.throbber_state,
                    );
                    if width > 2 {
                        let clipped = truncate_to_width(&label, width - 2);
                        buf.set_stringn(x.saturating_add(2), y, &clipped, width - 2, muted);
                    }
                }
            }

            if progress == ConsentProgress::Closed || error_msg.is_some() {
                render_hint_spans(
                    x,
                    bottom_y,
                    width,
                    &[
                        ("Enter", body, Some(HitTarget::Key(KeyCode::Enter))),
                        (" Reopen", muted, Some(HitTarget::Key(KeyCode::Enter))),
                        ("   ", muted, None),
                        ("Esc", body, Some(HitTarget::Key(KeyCode::Esc))),
                        (
                            " Skip (record only this run)",
                            muted,
                            Some(HitTarget::Key(KeyCode::Esc)),
                        ),
                    ],
                    &mut state.hit_map,
                    buf,
                );
            } else {
                render_hint_spans(
                    x,
                    bottom_y,
                    width,
                    &[
                        ("Esc", body, Some(HitTarget::Key(KeyCode::Esc))),
                        (
                            " Skip (record only this run)",
                            muted,
                            Some(HitTarget::Key(KeyCode::Esc)),
                        ),
                    ],
                    &mut state.hit_map,
                    buf,
                );
            }
        }
        OnboardingStep::ApiKey(input) => {
            let mut y = top_y;
            if y < bottom_y {
                buf.set_stringn(x, y, "API key", width, primary_bold);
                y = y.saturating_add(2);
            }
            for wrapped in wrap_text(
                "Paste an API key for translation and reply suggestions. Stored only in Windows Credential Manager.",
                width,
            ) {
                if y < bottom_y {
                    buf.set_stringn(x, y, &wrapped, width, body);
                    y = y.saturating_add(1);
                }
            }
            for wrapped in wrap_text(
                "OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA",
                width,
            ) {
                if y < bottom_y {
                    buf.set_stringn(x, y, &wrapped, width, muted);
                    y = y.saturating_add(1);
                }
            }
            y = y.saturating_add(1);

            if y < bottom_y {
                let rem_h = bottom_y.saturating_sub(y);
                let _ = render_key_input_rows(
                    Rect::new(x, y, w, rem_h),
                    input,
                    theme,
                    &mut state.throbber_state,
                    buf,
                );
            }

            let full_hints: &[(&str, Style, Option<HitTarget>)] = &[
                ("Enter", body, Some(HitTarget::Key(KeyCode::Enter))),
                (" OK", muted, Some(HitTarget::Key(KeyCode::Enter))),
                ("   ", muted, None),
                ("Esc", body, Some(HitTarget::Key(KeyCode::Esc))),
                (
                    " Start without key (transcription only)",
                    muted,
                    Some(HitTarget::Key(KeyCode::Esc)),
                ),
            ];
            let compact_hints: &[(&str, Style, Option<HitTarget>)] = &[
                ("Enter", body, Some(HitTarget::Key(KeyCode::Enter))),
                (" OK", muted, Some(HitTarget::Key(KeyCode::Enter))),
                ("   ", muted, None),
                ("Esc", body, Some(HitTarget::Key(KeyCode::Esc))),
                (
                    " Skip (transcription only)",
                    muted,
                    Some(HitTarget::Key(KeyCode::Esc)),
                ),
            ];
            let full_w: usize = full_hints.iter().map(|(s, _, _)| display_width(s)).sum();
            let chosen_hints = if full_w <= width {
                full_hints
            } else {
                compact_hints
            };
            render_hint_spans(x, bottom_y, width, chosen_hints, &mut state.hit_map, buf);
        }
        OnboardingStep::ModelSelect(picker) => {
            let mut y = top_y;
            if y < bottom_y {
                buf.set_stringn(x, y, "Select model", width, primary_bold);
                y = y.saturating_add(2);
            }
            if y < bottom_y {
                let picker_h = bottom_y.saturating_sub(y);
                let sb_x = area.x.saturating_add(area.width.saturating_sub(1));
                let mut render_ctx = RenderCtx {
                    theme,
                    hit_map: &mut state.hit_map,
                    throbber: &mut state.throbber_state,
                    now: Instant::now(),
                };
                render_model_picker_with_ctx(
                    Rect::new(x, y, w, picker_h),
                    Some(Rect::new(sb_x, y, 1, picker_h)),
                    picker,
                    false,
                    &mut render_ctx,
                    buf,
                );
            }
            render_hint_spans(
                x,
                bottom_y,
                width,
                &[
                    ("↑", body, Some(HitTarget::Key(KeyCode::Up))),
                    ("↓", body, Some(HitTarget::Key(KeyCode::Down))),
                    (" Select   ", muted, None),
                    ("Enter", body, Some(HitTarget::Key(KeyCode::Enter))),
                    (
                        " Test and select",
                        muted,
                        Some(HitTarget::Key(KeyCode::Enter)),
                    ),
                    ("   ", muted, None),
                    ("Esc", body, Some(HitTarget::Key(KeyCode::Esc))),
                    (" Close", muted, Some(HitTarget::Key(KeyCode::Esc))),
                ],
                &mut state.hit_map,
                buf,
            );
        }
        OnboardingStep::Done(_) => {}
    }

    if !mouse_enabled {
        state.hit_map.clear();
    }
}

fn render_hint_spans(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(&str, Style, Option<HitTarget>)],
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for &(text, style, target) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            let cell_x = x.saturating_add(cursor as u16);
            buf.set_stringn(cell_x, y, &clipped, w, style);
            let w_u16 = w as u16;
            match (active_hit, target) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyEventState;
    use rtt_core::{ModelInfo, ModelKind, Provider};

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn key_with_kind(code: KeyCode, kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind,
            state: KeyEventState::NONE,
        }
    }

    fn render_buf(state: &mut OnboardingState, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        render_onboarding_in_buffer(area, state, &mut buf);
        buf
    }

    fn row_text(buf: &Buffer, y: u16) -> String {
        let mut row = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            row.push_str(sym);
            x = x.saturating_add(w);
        }
        row.trim_end().to_string()
    }

    fn all_text(buf: &Buffer) -> String {
        (0..buf.area.height)
            .map(|y| row_text(buf, y))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn missing_step_esc_advances_to_api_key_and_records_notice() {
        let t0 = Instant::now();
        let mut state =
            OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);
        assert_eq!(
            state.handle_key(press(KeyCode::Char('x')), t0),
            (false, OnboardingAction::None)
        );

        let (changed, action) = state.handle_key(press(KeyCode::Esc), t0);
        assert!(changed);
        assert_eq!(action, OnboardingAction::None);
        assert!(matches!(state.step(), OnboardingStep::ApiKey(_)));

        // Skipping API key preserves record_only and MISSING_LIVE_CAPTIONS_NOTICE.
        let (changed, action) = state.handle_key(press(KeyCode::Esc), t0);
        assert!(changed);
        assert_eq!(action, OnboardingAction::None);
        assert_eq!(
            state.outcome(),
            Some(&FirstRunOutcome::Proceed {
                record_only: true,
                startup_notices: vec![MISSING_LIVE_CAPTIONS_NOTICE.to_string()],
            })
        );
    }

    #[test]
    fn consent_waiting_ignores_enter_while_closed_and_error_reopen_on_enter() {
        let t0 = Instant::now();
        let mut state = OnboardingState::new(
            LiveCaptionsAvailability::NeedsConsent,
            false,
            Theme::Plain,
            t0,
        );

        // WaitingForUser: Enter must be ignored.
        assert_eq!(
            state.handle_key(press(KeyCode::Enter), t0),
            (false, OnboardingAction::None)
        );
        let wait_buf = render_buf(&mut state, 80, 12);
        let wait_bottom = row_text(&wait_buf, 11);
        assert!(
            wait_bottom.contains("Esc Skip (record only this run)"),
            "got: {wait_bottom}"
        );
        assert!(!wait_bottom.contains("Reopen"), "got: {wait_bottom}");

        // Closed: Enter reopens and restarts consent timers.
        let t1 = t0 + Duration::from_secs(3);
        let _ = state.on_consent_progress(ConsentProgress::Closed, t1);
        let closed_buf = render_buf(&mut state, 80, 12);
        let closed_text = all_text(&closed_buf);
        assert!(
            closed_text.contains("Live Captions window was closed."),
            "got:\n{closed_text}"
        );
        assert!(
            closed_text.contains("Enter Reopen   Esc Skip (record only this run)"),
            "got:\n{closed_text}"
        );

        let (changed, action) = state.handle_key(press(KeyCode::Enter), t1);
        assert!(changed);
        assert_eq!(action, OnboardingAction::StartConsent);
        assert!(matches!(
            state.step(),
            OnboardingStep::LiveCaptionsConsent {
                progress: ConsentProgress::WaitingForUser,
                error: None,
                ..
            }
        ));

        // Start error also shows error line, Reopen hint, and allows Enter to retry.
        state.on_consent_start_error("launch failed".to_string());
        let err_buf = render_buf(&mut state, 80, 12);
        let err_text = all_text(&err_buf);
        assert!(err_text.contains("launch failed"), "got:\n{err_text}");
        assert!(
            err_text.contains("Enter Reopen   Esc Skip (record only this run)"),
            "got:\n{err_text}"
        );
        let (changed, action) = state.handle_key(press(KeyCode::Enter), t1);
        assert!(changed);
        assert_eq!(action, OnboardingAction::StartConsent);
    }

    #[test]
    fn api_key_narrow_hints_fallback_and_busy_esc_cancels_backend() {
        let t0 = Instant::now();
        let mut state =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);

        // Wide enough for full hint: "Enter OK   Esc Start without key (transcription only)" (53 cols + 2 padding).
        let wide_buf = render_buf(&mut state, 60, 12);
        let wide_bottom = row_text(&wide_buf, 11);
        assert!(
            wide_bottom.contains("Enter OK   Esc Start without key (transcription only)"),
            "got: {wide_bottom}"
        );

        // Narrower than 53 inner cols falls back to compact label while keeping Esc clickable across key+label.
        let narrow_buf = render_buf(&mut state, 48, 12);
        let narrow_bottom = row_text(&narrow_buf, 11);
        assert!(
            narrow_bottom.contains("Enter OK   Esc Skip (transcription only)"),
            "got: {narrow_bottom}"
        );
        let esc_hits: Vec<Rect> = state
            .hit_map()
            .entries()
            .iter()
            .filter_map(|&(rect, target)| (target == HitTarget::Key(KeyCode::Esc)).then_some(rect))
            .collect();
        assert_eq!(
            esc_hits.len(),
            1,
            "Esc key + compact label should merge into one HitTarget"
        );
        assert!(
            esc_hits[0].width > 3,
            "merged Esc hit rect should cover label too, got {:?}",
            esc_hits[0]
        );

        // Key repeat/release filtering: Release ignored, Backspace repeat allowed, Enter repeat ignored.
        assert!(state.handle_paste("sk-test"));
        assert_eq!(
            state.handle_key(key_with_kind(KeyCode::Char('a'), KeyEventKind::Release), t0),
            (false, OnboardingAction::None)
        );
        assert_eq!(
            state.handle_key(key_with_kind(KeyCode::Enter, KeyEventKind::Repeat), t0),
            (false, OnboardingAction::None)
        );
        assert_eq!(
            state.handle_key(key_with_kind(KeyCode::Backspace, KeyEventKind::Repeat), t0),
            (true, OnboardingAction::None)
        );

        // Busy ApiKey + Esc: KeyInputState clears busy before returning Cancel, so onboarding proceeds with None.
        let _ = state.apply_settings_update(&SettingsUpdate::Busy(SettingsTask::Listing), t0);
        let (changed, action) = state.handle_key(press(KeyCode::Esc), t0);
        assert!(changed);
        assert_eq!(action, OnboardingAction::None);
        assert!(matches!(
            state.outcome(),
            Some(FirstRunOutcome::Proceed { .. })
        ));
    }

    #[test]
    fn model_select_esc_returns_to_api_key_and_done_ignores_non_ctrl_c() {
        let t0 = Instant::now();
        let mut state =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
        let _ = state.apply_settings_update(
            &SettingsUpdate::Models {
                provider: Provider::OpenAi,
                last4: "1234".to_string(),
                pending: true,
                chat: vec![
                    ModelInfo {
                        id: "gpt-alpha".to_string(),
                        kind: ModelKind::Chat,
                        price: None,
                        suggested: true,
                    },
                    ModelInfo {
                        id: "gpt-beta".to_string(),
                        kind: ModelKind::Chat,
                        price: None,
                        suggested: false,
                    },
                ],
                speech: Vec::new(),
            },
            t0,
        );
        assert!(matches!(state.step(), OnboardingStep::ModelSelect(_)));

        // Navigation + filter typing work through OnboardingState::handle_key.
        assert_eq!(
            state.handle_key(press(KeyCode::Down), t0),
            (true, OnboardingAction::None)
        );
        assert_eq!(
            state.handle_key(press(KeyCode::Char('b')), t0),
            (true, OnboardingAction::None)
        );
        assert_eq!(
            state.handle_key(ctrl('u'), t0),
            (true, OnboardingAction::None)
        );

        // Esc returns to ApiKey and cancels backend.
        let (changed, action) = state.handle_key(press(KeyCode::Esc), t0);
        assert!(changed);
        assert_eq!(action, OnboardingAction::Settings(SettingsCommand::Cancel));
        assert!(matches!(state.step(), OnboardingStep::ApiKey(_)));

        // Advance to Done via Esc, then verify regular keys are ignored while Ctrl+C still quits.
        let _ = state.handle_key(press(KeyCode::Esc), t0);
        assert!(matches!(state.step(), OnboardingStep::Done(_)));
        assert_eq!(
            state.handle_key(press(KeyCode::Enter), t0),
            (false, OnboardingAction::None)
        );
        assert_eq!(
            state.handle_key(ctrl('c'), t0),
            (true, OnboardingAction::Quit)
        );
        assert_eq!(state.outcome(), Some(&FirstRunOutcome::Quit));
    }

    #[test]
    fn render_respects_tiny_area_short_height_and_mouse_disabled() {
        let t0 = Instant::now();
        let mut state =
            OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);

        // Width <= 2 renders nothing and clears hit_map.
        let _ = render_buf(&mut state, 2, 10);
        assert!(state.hit_map().entries().is_empty());

        // Short height (< 8) starts title on row 0 instead of row 1.
        let short_buf = render_buf(&mut state, 60, 6);
        assert_eq!(row_text(&short_buf, 0).trim(), "Live Captions unavailable");
        assert!(!state.hit_map().entries().is_empty());

        // Mouse disabled clears hit_map after rendering.
        state.set_mouse_enabled(false);
        let _ = render_buf(&mut state, 60, 12);
        assert!(state.hit_map().entries().is_empty());
    }
}
