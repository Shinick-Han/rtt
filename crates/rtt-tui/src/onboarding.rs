//! First-run onboarding state machine, injectable Live Captions availability/consent traits,
//! and frameless TestBackend renderer (`onboard-plan` 2.2, 4.6 L-5, 4.8 U-1..U-3, U-7).

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::StatefulWidget;
use ratatui::Frame;
use rtt_captions::first_run::{
    live_captions_availability, ConsentHelper, ConsentProgress, LiveCaptionsAvailability,
};
use rtt_core::ModelPurpose;
use rtt_session_core::{SettingsCommand, SettingsTask, SettingsUpdate};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::settings_ui::{
    render_key_input_rows, render_model_picker, KeyInputAction, KeyInputState, ModelPickerAction,
    ModelPickerState, ModelPickerUpdateResult,
};
use crate::state::SPINNER_TICK_INTERVAL;
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width, wrap_text};

/// Notice displayed and forwarded to runtime when Windows Live Captions is absent (`onboard-plan` L-5).
pub const MISSING_LIVE_CAPTIONS_NOTICE: &str =
    "이 Windows에는 라이브 캡션이 없습니다(Windows 11 22H2 이상 필요). 녹음과 재생만 쓸 수 있습니다.";

/// Polling interval for [`ConsentSession::poll`] (500ms, `onboard-plan` L-2).
pub const CONSENT_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Abstraction over [`ConsentHelper`] so first-run consent transitions can be tested deterministically.
pub trait ConsentSession: Send {
    /// Polls the current Live Captions consent / speech-pack download progress.
    fn poll(&mut self) -> ConsentProgress;

    /// Closes Live Captions only if this helper launched it.
    fn finish(self: Box<Self>);
}

struct RealConsentSession(ConsentHelper);

impl ConsentSession for RealConsentSession {
    fn poll(&mut self) -> ConsentProgress {
        self.0.poll()
    }

    fn finish(self: Box<Self>) {
        self.0.finish();
    }
}

/// Injectable first-run Live Captions probe and consent starter (`W6-onboard.md`).
pub trait FirstRunCaptions: Send {
    /// Checks whether Windows Live Captions is ready, needs first-run consent, or is missing.
    fn availability(&mut self) -> LiveCaptionsAvailability;

    /// Launches (or attaches to) a visible Live Captions window for user consent.
    fn start_consent(&mut self) -> Result<Box<dyn ConsentSession>, String>;
}

/// Production [`FirstRunCaptions`] backed by `rtt_captions::first_run`.
#[derive(Debug, Default)]
pub struct SystemFirstRunCaptions;

impl FirstRunCaptions for SystemFirstRunCaptions {
    fn availability(&mut self) -> LiveCaptionsAvailability {
        live_captions_availability()
    }

    fn start_consent(&mut self) -> Result<Box<dyn ConsentSession>, String> {
        ConsentHelper::start().map(|h| Box::new(RealConsentSession(h)) as Box<dyn ConsentSession>)
    }
}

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

    /// Returns a mutable reference to the current onboarding step (for rendering/tests).
    pub fn step_mut(&mut self) -> &mut OnboardingStep {
        &mut self.step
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
    if area.width <= 2 || area.height == 0 {
        return;
    }

    let theme = state.theme();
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
                buf.set_stringn(x, y, "라이브 캡션 없음", width, primary_bold);
                y = y.saturating_add(2);
            }
            for line in [
                "이 Windows에는 라이브 캡션이 없습니다(Windows 11 22H2 이상 필요).",
                "녹음과 재생만 쓸 수 있습니다.",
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
                &[("Enter", body), (" 계속", muted)],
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
                buf.set_stringn(x, y, "라이브 캡션 첫 설정", width, primary_bold);
                y = y.saturating_add(2);
            }
            for line in [
                "화면에 뜬 라이브 캡션 창에서 동의하면 음성 인식 파일을 받습니다(인터넷 필요).",
                "준비되면 자동으로 이어집니다.",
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
                        "라이브 캡션 창이 닫혔습니다. Enter로 다시 열거나 Esc로 건너뛸 수 있습니다.",
                        width,
                    );
                    buf.set_stringn(x, y, &msg, width, danger);
                } else {
                    let status_text = match progress {
                        ConsentProgress::Preparing => "음성 파일을 받는 중",
                        _ => "동의를 기다리는 중",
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
                        ("Enter", body),
                        (" 다시 열기   ", muted),
                        ("Esc", body),
                        (" 건너뛰기(이번에는 녹음만)", muted),
                    ],
                    buf,
                );
            } else {
                render_hint_spans(
                    x,
                    bottom_y,
                    width,
                    &[("Esc", body), (" 건너뛰기(이번에는 녹음만)", muted)],
                    buf,
                );
            }
        }
        OnboardingStep::ApiKey(input) => {
            let mut y = top_y;
            if y < bottom_y {
                buf.set_stringn(x, y, "API 키", width, primary_bold);
                y = y.saturating_add(2);
            }
            for wrapped in wrap_text(
                "번역과 답변 추천에 쓸 API 키를 붙여 넣으세요. 키는 이 PC의 자격 증명 관리자에만 저장됩니다.",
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

            render_hint_spans(
                x,
                bottom_y,
                width,
                &[
                    ("Enter", body),
                    (" 확인   ", muted),
                    ("Esc", body),
                    (" 키 없이 시작(받아 적기만)", muted),
                ],
                buf,
            );
        }
        OnboardingStep::ModelSelect(picker) => {
            let mut y = top_y;
            if y < bottom_y {
                buf.set_stringn(x, y, "모델 고르기", width, primary_bold);
                y = y.saturating_add(2);
            }
            if y < bottom_y {
                let picker_h = bottom_y.saturating_sub(y);
                let sb_x = area.x.saturating_add(area.width.saturating_sub(1));
                render_model_picker(
                    Rect::new(x, y, w, picker_h),
                    Some(Rect::new(sb_x, y, 1, picker_h)),
                    picker,
                    false,
                    theme,
                    &mut state.throbber_state,
                    buf,
                );
            }
            render_hint_spans(
                x,
                bottom_y,
                width,
                &[
                    ("↑↓", body),
                    (" 고르기   ", muted),
                    ("Enter", body),
                    (" 시험 후 고르기   ", muted),
                    ("Esc", body),
                    (" 닫기", muted),
                ],
                buf,
            );
        }
        OnboardingStep::Done(_) => {}
    }
}

fn render_hint_spans(x: u16, y: u16, max_width: usize, spans: &[(&str, Style)], buf: &mut Buffer) {
    let mut cursor = 0usize;
    for &(text, style) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            buf.set_stringn(x.saturating_add(cursor as u16), y, &clipped, w, style);
            cursor = cursor.saturating_add(w);
        }
    }
}
