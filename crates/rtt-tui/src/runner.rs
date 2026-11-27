//! Main-thread event loop, non-blocking [`TuiSink`], single-threaded [`SessionBackend`]
//! integration (session-plan.md 2.2), global hotkey wiring, and runtime assembly for `rtt`.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event};
use rtt_audio::{RodioPlayer, WasapiActivityMeter, WasapiRecorder};
use rtt_captions::installed_caption_locales;
use rtt_core::{
    CaptionLocale, CaptionSource, Clock, Config, Lang, Provider, StopToken, SystemClock, UiCommand,
    UiCommandSink, UiSink, UiUpdate,
};
use rtt_llm::{KeySource, KeyStore};
use rtt_runtime::assembly::{prepare_assembly, AssembledRuntime};
use rtt_runtime::SharedEngineGate;
use rtt_session::{
    load_tui_config, save_tui_config, SessionController, SessionControllerConfig,
    SettingsController,
};
use rtt_session_core::{
    ActivityMeter, CaptionLocaleState, CaptionLocaleSwitch, EngineGate, LanguageStatus,
    MicCaptionsSwitch, MicMode, Player, PlayerStatus, Recorder, RecordingStatus, SessionBackend,
    SessionCommand, SessionUpdate, SettingsBackend, SettingsCommand, SettingsStatus,
    SettingsUpdate, SpeakerParams, WorkMode,
};
use rtt_uicommon::clipboard::copy_text_to_clipboard;
use rtt_uicommon::format::current_local_offset;
use rtt_uicommon::hotkey::HotkeyHandle;

use crate::current_renderer::BoldCurrentRenderer;
use crate::onboarding::{
    render_onboarding, ConsentSession, FirstRunCaptions, FirstRunOutcome, OnboardingAction,
    OnboardingState, SystemFirstRunCaptions,
};
use crate::render::render_tui;
use crate::state::{TuiAction, TuiState};
use crate::terminal::LiveTerminal;
use crate::theme::Theme;

/// Maximum poll wait while idle: keeps `UiUpdate` reflection well under 100ms while keeping
/// idle CPU well below 1% of one core.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(33);

/// Maximum tick interval for polling [`SessionBackend::tick`] while recording or playing
/// (4 Hz = 250ms, docs/session-plan.md 2.2).
pub const SESSION_TICK_INTERVAL: Duration = Duration::from_millis(250);

/// No-op [`SessionBackend`] used when running without an attached session controller.
///
/// Always reports `wants_tick() == false` so idle redraws remain strictly 0.
#[derive(Debug, Default)]
pub struct NoopSessionBackend;

impl SessionBackend for NoopSessionBackend {
    fn handle(&mut self, _cmd: SessionCommand) -> Vec<SessionUpdate> {
        Vec::new()
    }

    fn on_ui_update(&mut self, _update: &UiUpdate) -> Vec<SessionUpdate> {
        Vec::new()
    }

    fn tick(&mut self) -> Vec<SessionUpdate> {
        Vec::new()
    }

    fn wants_tick(&self) -> bool {
        false
    }

    fn snapshot(&self) -> Vec<SessionUpdate> {
        vec![
            SessionUpdate::Mode(WorkMode::Translate),
            SessionUpdate::Mic {
                mode: MicMode::Off,
                captions: rtt_session_core::MicCaptionsState::Off,
            },
            SessionUpdate::Languages(LanguageStatus {
                caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
                installed: vec![CaptionLocale::EnUs],
                target: Lang::Ko,
            }),
            SessionUpdate::Recording(RecordingStatus::Idle),
            SessionUpdate::List(Vec::new()),
            SessionUpdate::Player(PlayerStatus::Closed),
        ]
    }

    fn shutdown(&mut self) -> Vec<SessionUpdate> {
        Vec::new()
    }
}

/// No-op [`SettingsBackend`] used when running without an attached [`SettingsController`].
#[derive(Debug, Default)]
pub struct NoopSettingsBackend;

impl SettingsBackend for NoopSettingsBackend {
    fn send(&mut self, _cmd: SettingsCommand) {}

    fn poll(&mut self) -> Vec<SettingsUpdate> {
        Vec::new()
    }

    fn status(&self) -> SettingsStatus {
        let cfg = Config::default();
        SettingsStatus {
            provider: Provider::OpenAi,
            base_url: cfg.effective_api_base(),
            key: None,
            translate_model: cfg.translate_model,
            reply_model: cfg.reply_model,
            notes_enabled: cfg.notes_enabled,
            notes_model: cfg.notes_model,
            notes_export: cfg.notes_export,
            notes_review: cfg.notes_review,
        }
    }
}

/// Non-blocking, thread-safe [`UiSink`] implementation feeding [`UiUpdate`]s into the TUI loop.
#[derive(Clone)]
pub struct TuiSink {
    tx: Arc<Mutex<Sender<UiUpdate>>>,
}

impl TuiSink {
    /// Creates a paired [`TuiSink`] and its receiving channel for the main TUI thread.
    #[must_use]
    pub fn channel() -> (Self, Receiver<UiUpdate>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                tx: Arc::new(Mutex::new(tx)),
            },
            rx,
        )
    }
}

impl UiSink for TuiSink {
    fn send(&self, update: UiUpdate) {
        if let Ok(guard) = self.tx.lock() {
            let _ = guard.send(update);
        } else {
            log::error!(target: "rtt_tui", "TuiSink mutex poisoned; dropping update");
        }
    }
}

impl fmt::Debug for TuiSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TuiSink").finish_non_exhaustive()
    }
}

/// Configuration options for running the RTT terminal UI event loop.
#[derive(Debug, Clone)]
pub struct TuiOptions {
    /// Global hotkey chord (e.g. `"ctrl+alt+r"`).
    pub hotkey: String,
    /// Whether to register the global Windows hotkey (disable in isolated demos/tests).
    pub enable_hotkey: bool,
    /// Optional external stop token to terminate the loop cleanly.
    pub stop_token: Option<StopToken>,
    /// Resolved color theme palette.
    pub theme: Theme,
    /// Optional sessions folder path shown at the top of the Sessions tab (U-7).
    pub sessions_dir_display: String,
    /// Optional starting directory for the F7 file explorer (loaded from `tui.json`, U-9).
    pub last_open_dir: Option<PathBuf>,
    /// Initial [`SessionUpdate`]s produced before loop entry (e.g. `play <file>` startup open).
    pub initial_session_updates: Vec<SessionUpdate>,
}

impl Default for TuiOptions {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+r".to_string(),
            enable_hotkey: true,
            stop_token: None,
            theme: Theme::Plain,
            sessions_dir_display: String::new(),
            last_open_dir: None,
            initial_session_updates: Vec::new(),
        }
    }
}

/// High-level launch options resolved from CLI arguments for [`run_tui_app`] (U-10, MU-6, U-L5).
#[derive(Debug, Clone, Default)]
pub struct TuiLaunchConfig {
    /// Resolved color theme palette.
    pub theme: Theme,
    /// Optional operating mode override (`--mode`); falls back to `tui.json`'s `default_mode`.
    pub mode_override: Option<WorkMode>,
    /// Optional microphone mode override (`--mic`, MU-6); falls back to `tui.json`'s `default_mic`.
    pub mic_override: Option<MicMode>,
    /// Optional one-shot translation target language override (`--to`, U-L5); not saved to `tui.json`.
    pub to_override: Option<Lang>,
    /// Optional initial caption recognition locale (`--from`, U-L5); sent as `SetCaptionLocale`.
    pub from_override: Option<CaptionLocale>,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
}

/// CLI startup overrides passed to [`prepare_tui_session_with_overrides`] (U-10, MU-6, U-L5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuiSessionOverrides {
    /// Optional operating mode override (`--mode`).
    pub mode: Option<WorkMode>,
    /// Optional microphone mode override (`--mic`).
    pub mic: Option<MicMode>,
    /// Optional one-shot translation target language override (`--to`), never persisted to `tui.json`.
    pub to: Option<Lang>,
    /// Optional initial Live Captions recognition locale (`--from`), dispatched as `SetCaptionLocale`.
    pub from: Option<CaptionLocale>,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
}

/// Assembled pre-loop TUI session components produced by [`prepare_tui_session`].
///
/// Separating controller + gate creation from [`AssembledRuntime::start_gated`] ensures that
/// `play <file>` updates [`SharedEngineGate`] **before** the gated caption supervisor starts
/// (so pre-transcribed files never transiently spawn Live Captions, C-1 / U-10).
pub struct PreparedTuiSession {
    /// Single-threaded session controller implementing [`SessionBackend`].
    pub controller: SessionController,
    /// Shared runtime engine gate synced to initial mode and startup `play <file>` state.
    pub gate: Arc<SharedEngineGate>,
    /// Display string of the resolved `sessions_dir` for the Sessions screen (U-7).
    pub sessions_dir_display: String,
    /// Persisted `last_open_dir` from `tui.json` for the file explorer (U-9).
    pub last_open_dir: Option<PathBuf>,
    /// Any `tui.json` load notices to forward into `AssemblyConfig::startup_notices`.
    pub config_notices: Vec<String>,
    /// Session updates emitted by startup `play <file>` (applied after `snapshot()`).
    pub initial_session_updates: Vec<SessionUpdate>,
    /// Whether mouse input is enabled (`tui.json` `mouse`, M-10).
    pub mouse_enabled: bool,
    /// Whether the Live notes pane is initially shown (`tui.json` `notes_pane`, L-6).
    pub notes_pane: bool,
}

/// Factory building an [`ActivityMeter`] from loaded [`SpeakerParams`] and a shared [`Clock`].
pub type ActivityMeterFactory =
    Box<dyn FnOnce(SpeakerParams, Arc<dyn Clock>) -> Arc<dyn ActivityMeter>>;

/// Injectable hardware/backend dependencies for [`prepare_tui_session_with_deps`] (MU-7).
pub struct TuiSessionDeps {
    /// Primary audio recorder (system output loopback by default).
    pub recorder: Box<dyn Recorder>,
    /// Optional secondary microphone recorder for dual-track recording (MS-3, MU-7).
    pub mic_recorder: Option<Box<dyn Recorder>>,
    /// Audio player for recorded sessions and external files.
    pub player: Box<dyn Player>,
    /// Optional factory creating the [`ActivityMeter`] from `tui.json`'s [`SpeakerParams`]
    /// and the shared [`Clock`] (MU-7, RT-1).
    pub make_meter: Option<ActivityMeterFactory>,
    /// Shared clock used across session controller, activity meter, caption source, and engine.
    pub clock: Arc<dyn Clock>,
}

/// Loads `tui.json`, resolves the initial [`WorkMode`] (`mode_override` or `default_mode`),
/// builds the [`SharedEngineGate`] and [`SessionController`], and executes startup `OpenFile`
/// when `play_file` is supplied (U-10, C-1).
#[must_use]
pub fn prepare_tui_session(
    data_dir: &Path,
    mode_override: Option<WorkMode>,
    play_file: Option<PathBuf>,
    recorder: Box<dyn Recorder>,
    player: Box<dyn Player>,
    clock: Arc<dyn Clock>,
) -> PreparedTuiSession {
    prepare_tui_session_with_deps(
        data_dir,
        mode_override,
        None,
        play_file,
        TuiSessionDeps {
            recorder,
            mic_recorder: None,
            player,
            make_meter: None,
            clock,
        },
    )
}

/// Loads `tui.json`, resolves initial [`WorkMode`] and [`MicMode`] (`mode_override` /
/// `mic_override` falling back to `default_mode` / `default_mic`), builds [`SharedEngineGate`]
/// (with optional [`ActivityMeter`] + [`SpeakerParams`]) and [`SessionController`] (with optional
/// microphone [`Recorder`]), and executes startup `OpenFile` when `play_file` is supplied
/// (U-10, C-1, MU-7).
#[must_use]
pub fn prepare_tui_session_with_deps(
    data_dir: &Path,
    mode_override: Option<WorkMode>,
    mic_override: Option<MicMode>,
    play_file: Option<PathBuf>,
    deps: TuiSessionDeps,
) -> PreparedTuiSession {
    prepare_tui_session_with_overrides(
        data_dir,
        TuiSessionOverrides {
            mode: mode_override,
            mic: mic_override,
            to: None,
            from: None,
            play_file,
        },
        deps,
    )
}

/// Loads `tui.json`, applies one-shot CLI overrides (`--mode`, `--mic`, `--to`, `--from`,
/// `play <file>`), builds [`SharedEngineGate`] and [`SessionController`], and dispatches startup
/// `SetCaptionLocale` (`--from`) and `OpenFile` (`play <file>`) without mutating `tui.json`
/// for `--to` (U-10, C-1, MU-7, U-L5, U-L6).
#[must_use]
pub fn prepare_tui_session_with_overrides(
    data_dir: &Path,
    overrides: TuiSessionOverrides,
    deps: TuiSessionDeps,
) -> PreparedTuiSession {
    let loaded_tui = load_tui_config(data_dir);
    let initial_mode = overrides.mode.unwrap_or(loaded_tui.config.default_mode);
    let initial_mic = overrides.mic.unwrap_or(loaded_tui.config.default_mic);
    let initial_target = overrides.to.unwrap_or(loaded_tui.config.target_language);
    let speaker_params = loaded_tui.config.speaker;
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local_offset = current_local_offset();

    let mut ctrl_cfg = SessionControllerConfig::from_tui_config(
        &loaded_tui.config,
        user_profile.as_deref(),
        data_dir.to_path_buf(),
        local_offset,
    );
    ctrl_cfg.initial_mode = initial_mode;
    ctrl_cfg.initial_mic = initial_mic;
    ctrl_cfg.target_language = initial_target;
    ctrl_cfg.installed_caption_locales = installed_caption_locales();
    let sessions_dir_display = ctrl_cfg.sessions_dir.to_string_lossy().into_owned();

    let mut gate = SharedEngineGate::from_mode(initial_mode);
    if let Some(make_meter) = deps.make_meter {
        let meter = make_meter(speaker_params, Arc::clone(&deps.clock));
        gate = gate.with_speaker(meter, speaker_params);
    }
    let gate = Arc::new(gate);
    gate.set_target_language(initial_target);

    let mut controller = SessionController::new(
        ctrl_cfg,
        deps.recorder,
        deps.player,
        Arc::clone(&gate) as Arc<dyn EngineGate>,
        deps.clock,
    );
    if let Some(mic_recorder) = deps.mic_recorder {
        controller = controller.with_mic_recorder(mic_recorder);
    }

    let mut initial_session_updates = Vec::new();
    if let Some(locale) = overrides.from {
        initial_session_updates.extend(controller.handle(SessionCommand::SetCaptionLocale(locale)));
    }
    if let Some(path) = overrides.play_file {
        initial_session_updates.extend(controller.handle(SessionCommand::OpenFile(path)));
    }

    PreparedTuiSession {
        controller,
        gate,
        sessions_dir_display,
        last_open_dir: loaded_tui.config.last_open_dir,
        config_notices: loaded_tui.notices,
        initial_session_updates,
        mouse_enabled: loaded_tui.config.mouse,
        notes_pane: loaded_tui.config.notes_pane,
    }
}

/// Errors returned while starting or running the RTT terminal application.
#[derive(Debug)]
pub enum TuiError {
    /// Terminal, runtime, or I/O failure.
    Io(io::Error),
}

impl fmt::Display for TuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "TUI I/O error: {err}"),
        }
    }
}

impl std::error::Error for TuiError {}

impl From<io::Error> for TuiError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

enum HotkeyEvent {
    Triggered,
    Failed,
}

/// Deterministic scheduler enforcing the 2.2 redraw/tick contract:
/// - Calls `backend.tick()` **only** when `backend.wants_tick()` is `true`.
/// - Caps polling rate to at most 4 Hz ([`SESSION_TICK_INTERVAL`]).
/// - Produces 0 ticks and 0 redraws whenever `backend.wants_tick()` is `false`.
#[derive(Debug, Default)]
pub struct SessionTickScheduler {
    next_tick: Option<Instant>,
}

impl SessionTickScheduler {
    /// Creates an idle tick scheduler.
    #[must_use]
    pub const fn new() -> Self {
        Self { next_tick: None }
    }

    /// Returns the next scheduled session tick deadline, if `backend.wants_tick()` is active.
    #[must_use]
    pub const fn next_deadline(&self) -> Option<Instant> {
        self.next_tick
    }

    /// Evaluates whether `backend.tick()` is due at `now`, applies returned updates to `state`,
    /// and returns `true` if `state` changed and needs a redraw.
    pub fn poll(
        &mut self,
        backend: &mut dyn SessionBackend,
        state: &mut TuiState,
        now: Instant,
    ) -> bool {
        if !backend.wants_tick() {
            self.next_tick = None;
            return false;
        }

        match self.next_tick {
            None => {
                self.next_tick = Some(now + SESSION_TICK_INTERVAL);
                false
            }
            Some(deadline) if now >= deadline => {
                let updates = backend.tick();
                let changed = if updates.is_empty() {
                    false
                } else {
                    state.apply_session_updates(updates)
                };
                self.next_tick = if backend.wants_tick() {
                    Some(now + SESSION_TICK_INTERVAL)
                } else {
                    None
                };
                changed
            }
            Some(_) => false,
        }
    }
}

/// Runs the interactive terminal event loop with a default [`NoopSessionBackend`].
pub fn run_tui_loop(
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
) -> Result<(), TuiError> {
    run_tui_loop_with_backend(
        options,
        updates_rx,
        on_command,
        Box::new(NoopSessionBackend),
    )
}

/// Runs the interactive terminal event loop on the calling (main) thread owning `backend`
/// exclusively (single-threaded, lock-free per docs/session-plan.md 2.2) until the user quits
/// (`q` / `Q` / Korean IME `q`-key alias / `Ctrl+C`) or `options.stop_token` is triggered.
///
/// Shutdown order: `backend.shutdown()` runs before `on_command(UiCommand::Quit)` and terminal
/// restoration so active recordings are finalized cleanly.
pub fn run_tui_loop_with_backend(
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    backend: Box<dyn SessionBackend>,
) -> Result<(), TuiError> {
    run_tui_loop_with_backends(
        options,
        updates_rx,
        on_command,
        backend,
        Box::new(NoopSettingsBackend),
    )
}

/// Runs the interactive terminal event loop with both a [`SessionBackend`] and a
/// [`SettingsBackend`] (`onboard-plan` section 3.4).
pub fn run_tui_loop_with_backends(
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    backend: Box<dyn SessionBackend>,
    settings_backend: Box<dyn SettingsBackend>,
) -> Result<(), TuiError> {
    let live = LiveTerminal::enter()?;
    run_tui_loop_on_terminal(
        live,
        options,
        updates_rx,
        on_command,
        backend,
        settings_backend,
        true,
        true,
        None,
    )
}

/// Persists the `notes_pane` visibility flag to `<data_dir>/tui.json` using the existing
/// resilient config loader/writer, refusing to overwrite a corrupt `tui.json` (L-6).
pub fn persist_notes_pane_config(data_dir: &Path, visible: bool) {
    let loaded = load_tui_config(data_dir);
    if !loaded.notices.is_empty() && data_dir.join("tui.json").exists() {
        return;
    }
    let mut cfg = loaded.config;
    cfg.notes_pane = visible;
    let _ = save_tui_config(data_dir, &cfg);
}

fn apply_onboarding_action(
    action: OnboardingAction,
    first_run: &mut dyn FirstRunCaptions,
    settings_backend: &mut dyn SettingsBackend,
    state: &mut OnboardingState,
    consent_session: &mut Option<Box<dyn ConsentSession>>,
) -> Option<FirstRunOutcome> {
    match action {
        OnboardingAction::None => None,
        OnboardingAction::StartConsent => {
            if let Some(old) = consent_session.take() {
                old.finish();
            }
            match first_run.start_consent() {
                Ok(session) => *consent_session = Some(session),
                Err(err) => state.on_consent_start_error(err),
            }
            None
        }
        OnboardingAction::FinishConsent => {
            if let Some(session) = consent_session.take() {
                session.finish();
            }
            None
        }
        OnboardingAction::Settings(cmd) => {
            settings_backend.send(cmd);
            None
        }
        OnboardingAction::Quit => {
            if let Some(session) = consent_session.take() {
                session.finish();
            }
            settings_backend.send(SettingsCommand::Cancel);
            Some(FirstRunOutcome::Quit)
        }
    }
}

fn run_onboarding_on_terminal(
    live: &mut LiveTerminal,
    first_run: &mut dyn FirstRunCaptions,
    settings_backend: &mut dyn SettingsBackend,
    state: &mut OnboardingState,
) -> Result<FirstRunOutcome, TuiError> {
    let mut consent_session: Option<Box<dyn ConsentSession>> = None;
    if state.wants_initial_consent_start() {
        match first_run.start_consent() {
            Ok(session) => consent_session = Some(session),
            Err(err) => state.on_consent_start_error(err),
        }
    }

    let mut dirty = true;
    loop {
        if let Some(outcome) = state.outcome().cloned() {
            if let Some(session) = consent_session.take() {
                session.finish();
            }
            return Ok(outcome);
        }

        // 1. Drain async SettingsUpdates (listing, probing, applying).
        let now = Instant::now();
        for update in settings_backend.poll() {
            let (changed, action) = state.apply_settings_update(&update, now);
            if changed {
                dirty = true;
            }
            if let OnboardingAction::Settings(cmd) = action {
                settings_backend.send(cmd);
            }
        }

        // 2. Advance spinner and 500ms ConsentHelper polling.
        let (tick_changed, should_poll_consent) = state.tick(now);
        if tick_changed {
            dirty = true;
        }
        if should_poll_consent {
            if let Some(ref mut session) = consent_session {
                let progress = session.poll();
                let (changed, action) = state.on_consent_progress(progress, now);
                if changed {
                    dirty = true;
                }
                if action == OnboardingAction::FinishConsent {
                    if let Some(done_session) = consent_session.take() {
                        done_session.finish();
                    }
                }
            }
        }

        if let Some(outcome) = state.outcome().cloned() {
            if let Some(session) = consent_session.take() {
                session.finish();
            }
            return Ok(outcome);
        }

        // 3. Draw only when dirty.
        if dirty {
            state.hit_map_mut().clear();
            live.terminal_mut()
                .draw(|frame| render_onboarding(frame, state))?;
            dirty = false;
            live.set_mouse_capture(state.wants_mouse_capture())?;
        }

        // 4. Poll terminal events up to earliest deadline or IDLE_POLL_INTERVAL.
        let wait = match state.next_deadline() {
            Some(deadline) => deadline
                .saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL),
            None => IDLE_POLL_INTERVAL,
        };

        if event::poll(wait)? {
            loop {
                match event::read()? {
                    Event::Key(key) => {
                        let (changed, action) = state.handle_key(key, Instant::now());
                        if changed {
                            dirty = true;
                        }
                        if let Some(outcome) = apply_onboarding_action(
                            action,
                            first_run,
                            settings_backend,
                            state,
                            &mut consent_session,
                        ) {
                            return Ok(outcome);
                        }
                    }
                    Event::Mouse(mouse) => {
                        let (changed, action) = state.handle_mouse(mouse, Instant::now());
                        if changed {
                            dirty = true;
                        }
                        if let Some(outcome) = apply_onboarding_action(
                            action,
                            first_run,
                            settings_backend,
                            state,
                            &mut consent_session,
                        ) {
                            return Ok(outcome);
                        }
                    }
                    Event::Paste(text) => {
                        if state.handle_paste(&text) {
                            dirty = true;
                        }
                    }
                    Event::Resize(_, _) => {
                        dirty = true;
                    }
                    _ => {}
                }

                if state.outcome().is_some() {
                    break;
                }
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
}

fn apply_tui_action(
    action: TuiAction,
    state: &mut TuiState,
    backend: &mut dyn SessionBackend,
    settings_backend: &mut dyn SettingsBackend,
    on_command: &UiCommandSink,
    dirty: &mut bool,
    should_quit: &mut bool,
) {
    match action {
        TuiAction::None => {}
        TuiAction::CopyToClipboard(text) => {
            let _ = copy_text_to_clipboard(&text);
        }
        TuiAction::Command(cmd) => {
            if cmd == UiCommand::Quit {
                *should_quit = true;
            }
            on_command(cmd);
        }
        TuiAction::Session(cmd) => {
            let updates = backend.handle(cmd);
            if state.apply_session_updates(updates) {
                *dirty = true;
            }
        }
        TuiAction::Sessions(cmds) => {
            for cmd in cmds {
                let updates = backend.handle(cmd);
                if state.apply_session_updates(updates) {
                    *dirty = true;
                }
            }
        }
        TuiAction::CommandAndSession(cmd, session_cmd) => {
            if cmd == UiCommand::Quit {
                *should_quit = true;
            }
            on_command(cmd);
            let updates = backend.handle(session_cmd);
            if state.apply_session_updates(updates) {
                *dirty = true;
            }
        }
        TuiAction::Settings(cmd) => {
            settings_backend.send(cmd);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_tui_loop_on_terminal(
    mut live: LiveTerminal,
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    mut backend: Box<dyn SessionBackend>,
    mut settings_backend: Box<dyn SettingsBackend>,
    mouse_enabled: bool,
    notes_pane: bool,
    tui_config_dir: Option<PathBuf>,
) -> Result<(), TuiError> {
    let mut state = TuiState::with_theme(current_local_offset(), options.theme);
    state.set_mouse_enabled(mouse_enabled);
    state.set_notes_pane(notes_pane);
    state.set_settings_status(settings_backend.status());
    if let Ok(exe_path) = std::env::current_exe() {
        state.set_exe_path_display(exe_path.to_string_lossy().into_owned());
    }
    if !options.sessions_dir_display.is_empty() {
        state.set_sessions_dir_display(options.sessions_dir_display);
    }
    if options.last_open_dir.is_some() {
        state.set_last_open_dir(options.last_open_dir);
    }
    let _ = state.apply_session_updates(backend.snapshot());
    let _ = state.apply_session_updates(options.initial_session_updates);
    let renderer = BoldCurrentRenderer;

    let (hk_tx, hk_rx) = mpsc::channel::<HotkeyEvent>();
    let hotkey_stop = StopToken::new();
    let hotkey_handle = if options.enable_hotkey {
        let tx_trig = hk_tx.clone();
        let tx_fail = hk_tx;
        let handle = HotkeyHandle::start(
            options.hotkey,
            hotkey_stop,
            Box::new(move || {
                let _ = tx_trig.send(HotkeyEvent::Triggered);
            }),
            Box::new(move || {
                let _ = tx_fail.send(HotkeyEvent::Failed);
            }),
        );
        if !handle.is_registered() {
            state.mark_hotkey_failed();
        }
        Some(handle)
    } else {
        None
    };

    let mut tick_scheduler = SessionTickScheduler::new();
    let mut dirty = true;
    let mut should_quit = false;
    let mut loop_err: Option<io::Error> = None;

    while !should_quit {
        if options
            .stop_token
            .as_ref()
            .is_some_and(StopToken::is_stopped)
        {
            break;
        }

        // 1. Drain all pending UiUpdates and tap them into SessionBackend (2.2).
        while let Ok(update) = updates_rx.try_recv() {
            let session_updates = backend.on_ui_update(&update);
            state.apply_update(update);
            let _ = state.apply_session_updates(session_updates);
            dirty = true;
        }

        // 1b. Drain async SettingsUpdates and forward any chained commands (Probed -> Apply).
        for settings_update in settings_backend.poll() {
            let (changed, follow_up) = state.apply_settings_update(settings_update);
            if changed {
                dirty = true;
            }
            if let Some(next_cmd) = follow_up {
                settings_backend.send(next_cmd);
            }
        }

        // 2. Drain global hotkey events.
        while let Ok(hk_evt) = hk_rx.try_recv() {
            match hk_evt {
                HotkeyEvent::Triggered => {
                    if let Some(cmd) = state.trigger_reply_request() {
                        on_command(cmd);
                    }
                }
                HotkeyEvent::Failed => {
                    if !state.hotkey_failed() {
                        state.mark_hotkey_failed();
                        dirty = true;
                    }
                }
            }
        }

        // 3. Advance local UI timers and (only when wants_tick()) SessionBackend at <= 4 Hz.
        let now = Instant::now();
        if state.tick(now) {
            dirty = true;
        }
        if tick_scheduler.poll(backend.as_mut(), &mut state, now) {
            dirty = true;
        }

        // 4. Redraw ONLY when state, size, or active timer changed (docs/session-plan.md 2.2).
        if dirty {
            state.hit_map_mut().clear();
            if let Err(err) = live
                .terminal_mut()
                .draw(|frame| render_tui(frame, &mut state, &renderer))
            {
                loop_err = Some(err);
                break;
            }
            dirty = false;
            if let Err(err) = live.set_mouse_capture(state.wants_mouse_capture()) {
                loop_err = Some(err);
                break;
            }
        }

        // 5. Wait for keyboard/mouse/resize events up to IDLE_POLL_INTERVAL (or earlier deadline).
        let earliest = match (state.next_timer_deadline(), tick_scheduler.next_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let wait = match earliest {
            Some(deadline) => deadline
                .saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL),
            None => IDLE_POLL_INTERVAL,
        };

        match event::poll(wait) {
            Ok(true) => {
                // Drain all immediately ready terminal events before next redraw.
                loop {
                    match event::read() {
                        Ok(Event::Key(key)) => {
                            let (changed, action) = state.handle_key(key, Instant::now());
                            if changed {
                                dirty = true;
                            }
                            if let Some(visible) = state.take_pending_notes_pane_save() {
                                if let Some(ref dir) = tui_config_dir {
                                    persist_notes_pane_config(dir, visible);
                                }
                            }
                            apply_tui_action(
                                action,
                                &mut state,
                                backend.as_mut(),
                                settings_backend.as_mut(),
                                &on_command,
                                &mut dirty,
                                &mut should_quit,
                            );
                        }
                        Ok(Event::Mouse(mouse)) => {
                            let (changed, action) = state.handle_mouse(mouse, Instant::now());
                            if changed {
                                dirty = true;
                            }
                            if let Some(visible) = state.take_pending_notes_pane_save() {
                                if let Some(ref dir) = tui_config_dir {
                                    persist_notes_pane_config(dir, visible);
                                }
                            }
                            apply_tui_action(
                                action,
                                &mut state,
                                backend.as_mut(),
                                settings_backend.as_mut(),
                                &on_command,
                                &mut dirty,
                                &mut should_quit,
                            );
                        }
                        Ok(Event::Paste(text)) => {
                            if state.handle_paste(&text) {
                                dirty = true;
                            }
                        }
                        Ok(Event::Resize(_, _)) => {
                            dirty = true;
                        }
                        Ok(_) => {}
                        Err(err) => {
                            loop_err = Some(err);
                            should_quit = true;
                            break;
                        }
                    }

                    if should_quit {
                        break;
                    }
                    match event::poll(Duration::ZERO) {
                        Ok(true) => continue,
                        Ok(false) => break,
                        Err(err) => {
                            loop_err = Some(err);
                            should_quit = true;
                            break;
                        }
                    }
                }
            }
            Ok(false) => {}
            Err(err) => {
                loop_err = Some(err);
                break;
            }
        }
    }

    if let Some(handle) = hotkey_handle {
        handle.stop_and_join();
    }

    // Finalize session (stop recording, unload player, flush transcript) before engine shutdown.
    let _ = backend.shutdown();

    // Ensure Quit is always emitted on exit (including external stop token or error).
    on_command(UiCommand::Quit);

    let restore_res = live.restore();
    if let Some(err) = loop_err {
        return Err(TuiError::Io(err));
    }
    restore_res?;
    Ok(())
}

/// Runs the complete RTT terminal application on the main thread using `rtt-session`,
/// `rtt-audio`, and gated `rtt-runtime` assembly (`prepare_assembly` + `AssembledRuntime::start_gated`,
/// docs/session-plan.md S4 / U-10, docs/mic-plan.md MU-7).
///
/// Startup order:
/// 1. Share a single [`SystemClock`] across caption source, [`WasapiActivityMeter`], engine,
///    and [`SessionController`].
/// 2. Load `config.json` and `tui.json`, build [`SharedEngineGate`] (with [`WasapiActivityMeter`]
///    and `tui.json` [`SpeakerParams`]) + [`SessionController`] (with primary and microphone
///    [`WasapiRecorder`]s and [`RodioPlayer`]), and apply startup `play <file>` if requested.
/// 3. Start `AssembledRuntime::start_gated` (pipeline + gated captions supervisor passing
///    `gate.mic_switch()` into each created caption source).
///
/// Shutdown order (docs/tasks/W6-session.md S4):
/// 1. `SessionController::shutdown()` (finalizes active recording, unloads player, writes `transcript.txt`).
/// 2. `UiCommand::Quit` + `AssembledRuntime::shutdown()` (stops mic meter + captions supervisor,
///    joins pipeline, flushes `usage.json`).
pub fn run_tui_app(
    data_dir: &Path,
    key_store: Arc<dyn KeyStore>,
    key_source: KeySource,
    launch: TuiLaunchConfig,
    make_caption_source: impl Fn(
            &Config,
            Arc<dyn Clock>,
            Arc<MicCaptionsSwitch>,
            Arc<CaptionLocaleSwitch>,
        ) -> Box<dyn CaptionSource>
        + Send
        + 'static,
) -> Result<(), TuiError> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let prepared_asm = prepare_assembly(data_dir, key_store.as_ref(), key_source.clone());
    let mut assembly_cfg = prepared_asm.assembly;
    assembly_cfg.clock = Arc::clone(&clock);

    // 3.4 wiring: construct SettingsController BEFORE starting the runtime so first-run steps
    // can configure API keys and models prior to launching live captions and the pipeline.
    let mut settings_controller = SettingsController::new(
        data_dir.to_path_buf(),
        assembly_cfg.config.clone(),
        Arc::clone(&key_store),
        key_source,
        Arc::clone(&prepared_asm.llm_switch),
        prepared_asm.initial_key,
    )
    .with_shared_prices(prepared_asm.shared_prices.clone())
    .with_notes_settings(prepared_asm.notes_settings.clone());
    settings_controller.start_price_backfill();

    // 2.2 / U-1: run only needed first-run steps BEFORE starting AssembledRuntime so Live Captions
    // consent runs visibly prior to hidden caption capture, and Ctrl+C exits cleanly.
    let mut first_run = SystemFirstRunCaptions;
    let availability = first_run.availability();
    let has_key = settings_controller.status().key.is_some();
    let initial_mouse = load_tui_config(data_dir).config.mouse;
    let mut onboarding = OnboardingState::new(availability, has_key, launch.theme, Instant::now());
    onboarding.set_mouse_enabled(initial_mouse);

    let mut effective_mode_override = launch.mode_override;
    let live_terminal = if onboarding.needs_ui() {
        let mut live = LiveTerminal::enter()?;
        match run_onboarding_on_terminal(
            &mut live,
            &mut first_run,
            &mut settings_controller,
            &mut onboarding,
        ) {
            Ok(FirstRunOutcome::Quit) => {
                live.restore()?;
                return Ok(());
            }
            Ok(FirstRunOutcome::Proceed {
                record_only,
                startup_notices,
            }) => {
                if record_only {
                    // L-5: one-shot RecordOnly for this run; never persisted to tui.json.
                    effective_mode_override = Some(WorkMode::RecordOnly);
                }
                assembly_cfg.startup_notices.extend(startup_notices);
                live
            }
            Err(err) => {
                let _ = live.restore();
                return Err(err);
            }
        }
    } else {
        LiveTerminal::enter()?
    };

    let prepared = prepare_tui_session_with_overrides(
        data_dir,
        TuiSessionOverrides {
            mode: effective_mode_override,
            mic: launch.mic_override,
            to: launch.to_override,
            from: launch.from_override,
            play_file: launch.play_file,
        },
        TuiSessionDeps {
            recorder: Box::new(WasapiRecorder::new()),
            mic_recorder: Some(Box::new(WasapiRecorder::new())),
            player: Box::new(RodioPlayer::new()),
            make_meter: Some(Box::new(|params, meter_clock| {
                Arc::new(WasapiActivityMeter::new(params, meter_clock))
            })),
            clock: Arc::clone(&clock),
        },
    );
    assembly_cfg.startup_notices.extend(prepared.config_notices);

    let caption_cfg = assembly_cfg.config.clone();
    let caption_clock = Arc::clone(&clock);
    let mic_switch = prepared.gate.mic_switch();
    let locale_switch = prepared.gate.locale_switch();
    let source_factory: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        make_caption_source(
            &caption_cfg,
            Arc::clone(&caption_clock),
            Arc::clone(&mic_switch),
            Arc::clone(&locale_switch),
        )
    });

    let tui_options = TuiOptions {
        hotkey: assembly_cfg.config.hotkey.clone(),
        enable_hotkey: true,
        stop_token: None,
        theme: launch.theme,
        sessions_dir_display: prepared.sessions_dir_display,
        last_open_dir: prepared.last_open_dir,
        initial_session_updates: prepared.initial_session_updates,
    };

    let cmd_slot: Arc<Mutex<Option<UiCommandSink>>> = Arc::new(Mutex::new(None));
    let cmd_forwarder = Arc::clone(&cmd_slot);
    let on_command: UiCommandSink = Box::new(move |cmd: UiCommand| {
        if let Ok(guard) = cmd_forwarder.lock() {
            if let Some(ref sink) = *guard {
                sink(cmd);
            }
        }
    });

    let (tui_sink, updates_rx) = TuiSink::channel();
    let shared_ui_sink: Arc<dyn UiSink> = Arc::new(tui_sink);

    let (runtime, command_sink) = match AssembledRuntime::start_gated_with_prices(
        assembly_cfg,
        source_factory,
        shared_ui_sink,
        Arc::clone(&prepared.gate),
        prepared_asm.shared_prices,
    ) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = live_terminal.restore();
            return Err(TuiError::Io(err));
        }
    };
    let settings_controller = settings_controller
        .with_destination_lister(runtime.destination_lister())
        .with_review_db_lister(runtime.review_db_lister())
        .with_review_trigger(runtime.review_trigger());
    if let Ok(mut guard) = cmd_slot.lock() {
        *guard = Some(command_sink);
    }

    // `run_tui_loop_on_terminal` calls `backend.shutdown()` BEFORE `on_command(UiCommand::Quit)`
    // and BEFORE we reach `runtime.shutdown()` below.
    let tui_result = run_tui_loop_on_terminal(
        live_terminal,
        tui_options,
        updates_rx,
        on_command,
        Box::new(prepared.controller),
        Box::new(settings_controller),
        prepared.mouse_enabled,
        prepared.notes_pane,
        Some(data_dir.to_path_buf()),
    );

    if let Ok(mut guard) = cmd_slot.lock() {
        guard.take();
    }
    let _report = runtime.shutdown();

    tui_result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_backend::FakeSessionBackend;
    use time::UtcOffset;

    #[test]
    fn redraw_rule_produces_zero_ticks_when_idle_and_caps_at_4hz_when_active() {
        let mut backend = FakeSessionBackend::new_demo();
        let mut state = TuiState::new(UtcOffset::UTC);
        let _ = state.apply_session_updates(backend.snapshot());
        let mut scheduler = SessionTickScheduler::new();

        let t0 = Instant::now();
        // Idle -> wants_tick is false -> 0 ticks / 0 redraws across arbitrary elapsed time.
        assert!(!backend.wants_tick());
        for step in 0..20 {
            let now = t0 + Duration::from_millis(step * 100);
            assert!(
                !scheduler.poll(&mut backend, &mut state, now),
                "idle scheduler must never trigger redraw"
            );
            assert!(scheduler.next_deadline().is_none());
        }

        // Start recording -> wants_tick is true -> ticks at most every 250ms (4 Hz).
        let _ = state.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));
        assert!(backend.wants_tick());

        // First poll arms the deadline without double-ticking.
        assert!(!scheduler.poll(&mut backend, &mut state, t0));
        assert_eq!(scheduler.next_deadline(), Some(t0 + SESSION_TICK_INTERVAL));

        // Before 250ms: no tick, no redraw.
        assert!(!scheduler.poll(&mut backend, &mut state, t0 + Duration::from_millis(249)));

        // At 250ms: exactly 1 tick -> redraw = true.
        assert!(scheduler.poll(&mut backend, &mut state, t0 + Duration::from_millis(250)));
        assert!(state.recording_badge().is_some());

        // Stop recording -> returns to 0 ticks immediately.
        let _ = state.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));
        assert!(!backend.wants_tick());
        assert!(!scheduler.poll(&mut backend, &mut state, t0 + Duration::from_secs(5)));
        assert!(scheduler.next_deadline().is_none());
    }
}
