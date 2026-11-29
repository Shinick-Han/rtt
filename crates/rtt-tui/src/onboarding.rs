//! First-run onboarding state machine, injectable Live Captions availability/consent traits,
//! and frameless TestBackend renderer (`onboard-plan` 2.2, 4.6 L-5, 4.8 U-1..U-3, U-7).

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use ratatui::layout::Rect;
use ratatui::widgets::StatefulWidget;
use ratatui::Frame;
use rtt_core::ModelPurpose;
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session_core::{SettingsCommand, SettingsTask, SettingsUpdate};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::chrome::ctx::RenderCtx;
use crate::chrome::hints::{
    border_hint_segments_to_spans, register_hint_segment_hits, select_hint_candidate_or_shortest,
};
use crate::hit::{HitMap, HitTarget, MouseInput, MouseTracker, WHEEL_STEP};
use crate::keymap::{
    self, Action, Binding, BindingId, HintCandidates, HintItem, KeyContext, KeyMatch, ModMatch,
};
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::model_picker::render_model_picker_with_ctx;
use crate::screens::settings::{
    render_key_input_rows, KeyInputAction, KeyInputState, ModelPickerAction, ModelPickerState,
    ModelPickerUpdateResult,
};
use crate::state::SPINNER_TICK_INTERVAL;
use crate::theme::Theme;
use crate::wrap::{render_span_line_clipped, truncate_to_width, wrap_text};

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

/// First-run onboarding binding identifiers (`split-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnboardingBinding {
    MissingContinue,
    ConsentSkip,
    ConsentReopen,

    KeyCancel,
    KeyClear,
    KeyBackspace,
    KeyPrevProvider,
    KeyNextProvider,
    KeyFocusUp,
    KeyFocusDown,
    KeyConfirm,

    ModelClose,
    ModelClear,
    ModelUp,
    ModelDown,
    ModelPageUp,
    ModelPageDown,
    ModelFirst,
    ModelLast,
    ModelBackspace,
    ModelConfirm,
}

/// Semantic actions performed by first-run onboarding keybindings (`split-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnboardingKeyAction {
    ContinueWithoutCaptions,
    SkipConsent,
    ReopenConsent,
    KeyInput(SettingsAction),
    ModelPicker(SettingsAction),
}

const B_MISSING_CONTINUE: BindingId = BindingId::Onboarding(OnboardingBinding::MissingContinue);
const B_CONSENT_SKIP: BindingId = BindingId::Onboarding(OnboardingBinding::ConsentSkip);
const B_CONSENT_REOPEN: BindingId = BindingId::Onboarding(OnboardingBinding::ConsentReopen);

const B_KEY_CONFIRM: BindingId = BindingId::Onboarding(OnboardingBinding::KeyConfirm);
const B_KEY_CANCEL: BindingId = BindingId::Onboarding(OnboardingBinding::KeyCancel);

const B_MODEL_UP: BindingId = BindingId::Onboarding(OnboardingBinding::ModelUp);
const B_MODEL_DOWN: BindingId = BindingId::Onboarding(OnboardingBinding::ModelDown);
const B_MODEL_CONFIRM: BindingId = BindingId::Onboarding(OnboardingBinding::ModelConfirm);
const B_MODEL_CLOSE: BindingId = BindingId::Onboarding(OnboardingBinding::ModelClose);

const BINDING_CONSENT_SKIP: Binding = Binding {
    id: B_CONSENT_SKIP,
    keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt)],
    hint_key: "Esc",
    hint_label: " Skip (record only this run)",
    clickable: true,
    action: Action::Onboarding(OnboardingKeyAction::SkipConsent),
};

const ONBOARDING_MISSING_BINDINGS: &[Binding] = &[Binding {
    id: B_MISSING_CONTINUE,
    keys: &[
        KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt),
    ],
    hint_key: "Enter",
    hint_label: " Continue",
    clickable: true,
    action: Action::Onboarding(OnboardingKeyAction::ContinueWithoutCaptions),
}];

const ONBOARDING_CONSENT_BINDINGS: &[Binding] = &[BINDING_CONSENT_SKIP];

const ONBOARDING_CLOSED_BINDINGS: &[Binding] = &[
    Binding {
        id: B_CONSENT_REOPEN,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Reopen",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ReopenConsent),
    },
    BINDING_CONSENT_SKIP,
];

const ONBOARDING_KEY_BINDINGS: &[Binding] = &[
    Binding {
        id: B_KEY_CANCEL,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Start without key (transcription only)",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::Cancel)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyClear),
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::ClearInput)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::Backspace)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyPrevProvider),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::PrevValue)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyNextProvider),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::NextValue)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyFocusUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::MoveUp)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::KeyFocusDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::MoveDown)),
    },
    Binding {
        id: B_KEY_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::KeyInput(SettingsAction::Confirm)),
    },
];

const ONBOARDING_MODEL_BINDINGS: &[Binding] = &[
    Binding {
        id: B_MODEL_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::Cancel)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelClear),
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::ClearInput)),
    },
    Binding {
        id: B_MODEL_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::MoveUp)),
    },
    Binding {
        id: B_MODEL_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::MoveDown)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::PageUp)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::PageDown)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::First)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::Last)),
    },
    Binding {
        id: BindingId::Onboarding(OnboardingBinding::ModelBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::Backspace)),
    },
    Binding {
        id: B_MODEL_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Test and select",
        clickable: true,
        action: Action::Onboarding(OnboardingKeyAction::ModelPicker(SettingsAction::Confirm)),
    },
];

const ONBOARDING_MISSING_HINTS: HintCandidates = &[&[HintItem::Full(B_MISSING_CONTINUE)]];

const ONBOARDING_CONSENT_HINTS: HintCandidates = &[&[HintItem::Full(B_CONSENT_SKIP)]];

const ONBOARDING_CLOSED_HINTS: HintCandidates = &[&[
    HintItem::Full(B_CONSENT_REOPEN),
    HintItem::Text("   "),
    HintItem::Full(B_CONSENT_SKIP),
]];

const ONBOARDING_KEY_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_KEY_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_KEY_CANCEL),
    ],
    &[
        HintItem::Full(B_KEY_CONFIRM),
        HintItem::Text("   "),
        HintItem::WithLabel(B_KEY_CANCEL, " Skip (transcription only)"),
    ],
];

const ONBOARDING_MODEL_HINTS: HintCandidates = &[&[
    HintItem::KeyOnly(B_MODEL_UP),
    HintItem::KeyOnly(B_MODEL_DOWN),
    HintItem::Text(" Select   "),
    HintItem::Full(B_MODEL_CONFIRM),
    HintItem::Text("   "),
    HintItem::Full(B_MODEL_CLOSE),
]];

/// Returns first-run onboarding bindings for `ctx` (`split-plan` 4.1).
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::OnboardingCaptionsMissing => ONBOARDING_MISSING_BINDINGS,
        KeyContext::OnboardingCaptionsConsent => ONBOARDING_CONSENT_BINDINGS,
        KeyContext::OnboardingCaptionsClosed => ONBOARDING_CLOSED_BINDINGS,
        KeyContext::OnboardingKey => ONBOARDING_KEY_BINDINGS,
        KeyContext::OnboardingModel => ONBOARDING_MODEL_BINDINGS,
        _ => &[],
    }
}

/// Returns first-run onboarding hint candidates for `ctx` (`split-plan` 4.1).
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::OnboardingCaptionsMissing => ONBOARDING_MISSING_HINTS,
        KeyContext::OnboardingCaptionsConsent => ONBOARDING_CONSENT_HINTS,
        KeyContext::OnboardingCaptionsClosed => ONBOARDING_CLOSED_HINTS,
        KeyContext::OnboardingKey => ONBOARDING_KEY_HINTS,
        KeyContext::OnboardingModel => ONBOARDING_MODEL_HINTS,
        _ => &[],
    }
}

/// Performs a first-run onboarding [`Action`] on `state` (`split-plan` 4.1).
pub(crate) fn perform(
    state: &mut OnboardingState,
    action: Action,
    now: Instant,
) -> (bool, OnboardingAction) {
    let Action::Onboarding(action) = action else {
        return (false, OnboardingAction::None);
    };

    match action {
        OnboardingKeyAction::ContinueWithoutCaptions => {
            if !matches!(state.step, OnboardingStep::LiveCaptionsMissing) {
                return (false, OnboardingAction::None);
            }
            state.record_only = true;
            if !state
                .startup_notices
                .iter()
                .any(|n| n == MISSING_LIVE_CAPTIONS_NOTICE)
            {
                state
                    .startup_notices
                    .push(MISSING_LIVE_CAPTIONS_NOTICE.to_string());
            }
            state.advance_after_captions();
            (true, OnboardingAction::None)
        }
        OnboardingKeyAction::SkipConsent => {
            if !matches!(state.step, OnboardingStep::LiveCaptionsConsent { .. }) {
                return (false, OnboardingAction::None);
            }
            state.record_only = true;
            state.advance_after_captions();
            (true, OnboardingAction::FinishConsent)
        }
        OnboardingKeyAction::ReopenConsent => {
            let can_reopen = matches!(
                state.step,
                OnboardingStep::LiveCaptionsConsent {
                    progress,
                    ref error,
                    ..
                } if progress == ConsentProgress::Closed || error.is_some()
            );
            if !can_reopen {
                return (false, OnboardingAction::None);
            }
            state.step = OnboardingStep::LiveCaptionsConsent {
                progress: ConsentProgress::WaitingForUser,
                started_at: now,
                elapsed: Duration::ZERO,
                error: None,
            };
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            state.next_consent_poll = Some(now + CONSENT_POLL_INTERVAL);
            (true, OnboardingAction::StartConsent)
        }
        OnboardingKeyAction::KeyInput(settings_action) => {
            let OnboardingStep::ApiKey(input) = &mut state.step else {
                return (false, OnboardingAction::None);
            };
            let (changed, outcome) = input.perform_action(settings_action);
            match outcome {
                KeyInputAction::None => (changed, OnboardingAction::None),
                KeyInputAction::Submit(cmd) => {
                    state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    (true, OnboardingAction::Settings(cmd))
                }
                KeyInputAction::Cancel => {
                    // Esc: start without API key (transcribe/record only, U-1).
                    let was_busy = input.is_busy();
                    state.finish_proceed();
                    let next_action = if was_busy {
                        OnboardingAction::Settings(SettingsCommand::Cancel)
                    } else {
                        OnboardingAction::None
                    };
                    (true, next_action)
                }
            }
        }
        OnboardingKeyAction::ModelPicker(settings_action) => {
            let OnboardingStep::ModelSelect(picker) = &mut state.step else {
                return (false, OnboardingAction::None);
            };
            let (changed, outcome) = picker.perform_action(settings_action);
            match outcome {
                ModelPickerAction::None => (changed, OnboardingAction::None),
                ModelPickerAction::Send(cmd) => {
                    state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    (true, OnboardingAction::Settings(cmd))
                }
                ModelPickerAction::Cancel => {
                    // Esc returns to API key entry and cancels pending backend state.
                    state.step = OnboardingStep::ApiKey(KeyInputState::new());
                    state.next_spinner_tick = None;
                    (true, OnboardingAction::Settings(SettingsCommand::Cancel))
                }
            }
        }
    }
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

    /// Returns the active onboarding [`KeyContext`], or `None` once finished.
    #[must_use]
    pub(crate) fn active_key_context(&self) -> Option<KeyContext> {
        match &self.step {
            OnboardingStep::LiveCaptionsMissing => Some(KeyContext::OnboardingCaptionsMissing),
            OnboardingStep::LiveCaptionsConsent {
                progress, error, ..
            } => {
                if *progress == ConsentProgress::Closed || error.is_some() {
                    Some(KeyContext::OnboardingCaptionsClosed)
                } else {
                    Some(KeyContext::OnboardingCaptionsConsent)
                }
            }
            OnboardingStep::ApiKey(_) => Some(KeyContext::OnboardingKey),
            OnboardingStep::ModelSelect(_) => Some(KeyContext::OnboardingModel),
            OnboardingStep::Done(_) => None,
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

        let Some(ctx) = self.active_key_context() else {
            return (false, OnboardingAction::None);
        };

        if let Some(binding) = keymap::lookup(ctx, &key) {
            return perform(self, binding.action, now);
        }

        // Free-text character typing stays outside bindings for key input and model filter.
        match &mut self.step {
            OnboardingStep::ApiKey(input) => {
                let (changed, _) = input.handle_char_key(key);
                (changed, OnboardingAction::None)
            }
            OnboardingStep::ModelSelect(picker) => {
                let (changed, _) = picker.handle_char_key(key);
                (changed, OnboardingAction::None)
            }
            _ => (false, OnboardingAction::None),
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

struct OnboardingLayout {
    area: Rect,
    x: u16,
    w: u16,
    width: usize,
    top_y: u16,
    bottom_y: u16,
}

impl OnboardingLayout {
    fn from_area(area: Rect) -> Self {
        let x = area.x.saturating_add(1);
        let w = area.width.saturating_sub(2);
        let width = usize::from(w);
        let top_y = if area.height >= 8 {
            area.y.saturating_add(1)
        } else {
            area.y
        };
        let bottom_y = area.y.saturating_add(area.height.saturating_sub(1));
        Self {
            area,
            x,
            w,
            width,
            top_y,
            bottom_y,
        }
    }
}

/// Buffer-level renderer backing [`render_onboarding`].
pub fn render_onboarding_in_buffer(area: Rect, state: &mut OnboardingState, buf: &mut Buffer) {
    state.hit_map.clear();
    if area.width <= 2 || area.height == 0 {
        return;
    }

    let layout = OnboardingLayout::from_area(area);
    let mouse_enabled = state.mouse_enabled;
    let mut render_ctx = RenderCtx {
        theme: state.theme,
        hit_map: &mut state.hit_map,
        throbber: &mut state.throbber_state,
        now: Instant::now(),
    };

    match &mut state.step {
        OnboardingStep::LiveCaptionsMissing => render_missing_step(&layout, &mut render_ctx, buf),
        OnboardingStep::LiveCaptionsConsent {
            progress,
            elapsed,
            error,
            ..
        } => render_consent_step(
            &layout,
            *progress,
            *elapsed,
            error.as_deref(),
            &mut render_ctx,
            buf,
        ),
        OnboardingStep::ApiKey(input) => render_api_key_step(&layout, input, &mut render_ctx, buf),
        OnboardingStep::ModelSelect(picker) => {
            render_model_select_step(&layout, picker, &mut render_ctx, buf)
        }
        OnboardingStep::Done(_) => {}
    }

    if !mouse_enabled {
        state.hit_map.clear();
    }
}

fn render_missing_step(layout: &OnboardingLayout, ctx: &mut RenderCtx<'_>, buf: &mut Buffer) {
    let primary_bold = ctx.theme.primary_bold();
    let body = ctx.theme.body();
    let mut y = layout.top_y;

    if y < layout.bottom_y {
        buf.set_stringn(
            layout.x,
            y,
            "Live Captions unavailable",
            layout.width,
            primary_bold,
        );
        y = y.saturating_add(2);
    }
    for line in [
        "Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later).",
        "Only recording and playback work.",
    ] {
        for wrapped in wrap_text(line, layout.width) {
            if y < layout.bottom_y {
                buf.set_stringn(layout.x, y, &wrapped, layout.width, body);
                y = y.saturating_add(1);
            }
        }
    }
    render_onboarding_hints(layout, KeyContext::OnboardingCaptionsMissing, ctx, buf);
}

fn render_consent_step(
    layout: &OnboardingLayout,
    progress: ConsentProgress,
    elapsed: Duration,
    error_msg: Option<&str>,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let primary_bold = ctx.theme.primary_bold();
    let body = ctx.theme.body();
    let muted = ctx.theme.muted();
    let danger = ctx.theme.danger();
    let mut y = layout.top_y;

    if y < layout.bottom_y {
        buf.set_stringn(
            layout.x,
            y,
            "Live Captions setup",
            layout.width,
            primary_bold,
        );
        y = y.saturating_add(2);
    }
    for line in [
        "Accept the prompt in the Live Captions window to download speech files (internet required).",
        "Setup continues automatically when ready.",
    ] {
        for wrapped in wrap_text(line, layout.width) {
            if y < layout.bottom_y {
                buf.set_stringn(layout.x, y, &wrapped, layout.width, body);
                y = y.saturating_add(1);
            }
        }
    }
    y = y.saturating_add(1);

    if y < layout.bottom_y {
        if let Some(err) = error_msg {
            let clipped = truncate_to_width(err, layout.width);
            buf.set_stringn(layout.x, y, &clipped, layout.width, danger);
        } else if progress == ConsentProgress::Closed {
            let msg = truncate_to_width(
                "Live Captions window was closed. Press Enter to reopen or Esc to skip.",
                layout.width,
            );
            buf.set_stringn(layout.x, y, &msg, layout.width, danger);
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
            let spin_w = layout.width.min(2) as u16;
            StatefulWidget::render(
                throbber,
                Rect::new(layout.x, y, spin_w, 1),
                buf,
                ctx.throbber,
            );
            if layout.width > 2 {
                let clipped = truncate_to_width(&label, layout.width - 2);
                buf.set_stringn(
                    layout.x.saturating_add(2),
                    y,
                    &clipped,
                    layout.width - 2,
                    muted,
                );
            }
        }
    }

    let hint_ctx = if progress == ConsentProgress::Closed || error_msg.is_some() {
        KeyContext::OnboardingCaptionsClosed
    } else {
        KeyContext::OnboardingCaptionsConsent
    };
    render_onboarding_hints(layout, hint_ctx, ctx, buf);
}

fn render_api_key_step(
    layout: &OnboardingLayout,
    input: &KeyInputState,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let primary_bold = ctx.theme.primary_bold();
    let body = ctx.theme.body();
    let muted = ctx.theme.muted();
    let mut y = layout.top_y;

    if y < layout.bottom_y {
        buf.set_stringn(layout.x, y, "API key", layout.width, primary_bold);
        y = y.saturating_add(2);
    }
    for wrapped in wrap_text(
        "Paste an API key for translation and reply suggestions. Stored only in Windows Credential Manager.",
        layout.width,
    ) {
        if y < layout.bottom_y {
            buf.set_stringn(layout.x, y, &wrapped, layout.width, body);
            y = y.saturating_add(1);
        }
    }
    for wrapped in wrap_text(
        "OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA",
        layout.width,
    ) {
        if y < layout.bottom_y {
            buf.set_stringn(layout.x, y, &wrapped, layout.width, muted);
            y = y.saturating_add(1);
        }
    }
    y = y.saturating_add(1);

    if y < layout.bottom_y {
        let rem_h = layout.bottom_y.saturating_sub(y);
        let _ = render_key_input_rows(
            Rect::new(layout.x, y, layout.w, rem_h),
            input,
            ctx.theme,
            ctx.throbber,
            buf,
        );
    }

    render_onboarding_hints(layout, KeyContext::OnboardingKey, ctx, buf);
}

fn render_model_select_step(
    layout: &OnboardingLayout,
    picker: &mut ModelPickerState,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let primary_bold = ctx.theme.primary_bold();
    let mut y = layout.top_y;

    if y < layout.bottom_y {
        buf.set_stringn(layout.x, y, "Select model", layout.width, primary_bold);
        y = y.saturating_add(2);
    }
    if y < layout.bottom_y {
        let picker_h = layout.bottom_y.saturating_sub(y);
        let sb_x = layout
            .area
            .x
            .saturating_add(layout.area.width.saturating_sub(1));
        render_model_picker_with_ctx(
            Rect::new(layout.x, y, layout.w, picker_h),
            Some(Rect::new(sb_x, y, 1, picker_h)),
            picker,
            false,
            ctx,
            buf,
        );
    }
    render_onboarding_hints(layout, KeyContext::OnboardingModel, ctx, buf);
}

fn render_onboarding_hints(
    layout: &OnboardingLayout,
    key_ctx: KeyContext,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let segments = select_hint_candidate_or_shortest(key_ctx, layout.width, layout.width);
    let spans = border_hint_segments_to_spans(&segments, ctx.theme);
    render_span_line_clipped(layout.x, layout.bottom_y, layout.width, &spans, buf);
    register_hint_segment_hits(
        layout.x,
        layout.bottom_y,
        layout.width,
        &segments,
        ctx.hit_map,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wrap::display_width;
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
