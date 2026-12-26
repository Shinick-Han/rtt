//! Main-thread event loop, non-blocking [`TuiSink`], single-threaded [`SessionBackend`]
//! integration (session-plan.md 2.2), global hotkey wiring, and runtime assembly for `rtt`.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event};
use rtt_core::{
    CaptionLocale, CaptionSource, Clock, Config, Lang, Provider, StopToken, SttBackend,
    SystemClock, Timestamp, UiCommand, UiCommandSink, UiSink, UiUpdate,
};
use rtt_runtime::app::{
    load_tui_config, new_settings_controller, save_tui_config, system_session_deps,
    update_tui_layout_config, KeySource, KeyStore, TuiLayoutConfig,
};
use rtt_runtime::assembly::{
    build_obsidian_context_source, build_streaming_caption_source, prepare_assembly,
    resolve_openai_stt_key, save_speaker_diarization, save_stt_backend, AssembledRuntime,
    StreamingCaptionDeps,
};
use rtt_runtime::SonioxCredentialStore;
use rtt_session_core::{
    CaptionLocaleState, CaptionLocaleSwitch, LanguageStatus, MicCaptionsSwitch, MicMode,
    PlayerStatus, RecordingStatus, SessionBackend, SessionCommand, SessionUpdate, SettingsBackend,
    SettingsCommand, SettingsStatus, SettingsUpdate, WorkMode,
};
use rtt_uicommon::clipboard::{copy_text_to_clipboard, read_text_from_clipboard};
use rtt_uicommon::format::current_local_offset;
use rtt_uicommon::hotkey::HotkeyHandle;

pub use rtt_runtime::app::{
    prepare_session as prepare_tui_session,
    prepare_session_with_deps as prepare_tui_session_with_deps,
    prepare_session_with_overrides as prepare_tui_session_with_overrides, ActivityMeterFactory,
    PreparedSession as PreparedTuiSession, SessionDeps as TuiSessionDeps,
    SessionOverrides as TuiSessionOverrides,
};

use crate::chrome::render_tui;
use crate::current_renderer::BoldCurrentRenderer;
use crate::key_config::RuntimeKeymap;
use crate::layout::PaneSizes;
use crate::onboarding::{
    render_onboarding, ConsentSession, FirstRunCaptions, FirstRunOutcome, OnboardingAction,
    OnboardingState, SystemFirstRunCaptions,
};
use crate::state::{soniox_translates, TuiAction, TuiState};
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
            SessionUpdate::TranslateMe(false),
            SessionUpdate::Recording(RecordingStatus::Idle),
            SessionUpdate::List(Vec::new()),
            SessionUpdate::Player(PlayerStatus::Closed),
        ]
    }

    fn shutdown(&mut self) -> Vec<SessionUpdate> {
        Vec::new()
    }
}

/// No-op [`SettingsBackend`] used when running without an attached
/// [`rtt_runtime::app::SettingsController`].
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
            reply_backend: rtt_core::ReplyBackend::Api,
            reply_model: cfg.reply_model,
            notes_enabled: cfg.notes_enabled,
            notes_model: cfg.notes_model,
            notes_export: cfg.notes_export,
            notes_review: cfg.notes_review,
            soniox_key: None,
            soniox_native_translate: cfg.soniox_native_translate,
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
    /// One-shot reply coach override, applied before Settings starts.
    pub reply_override: Option<crate::cli::ReplyOverride>,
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
    /// Optional session topic (`--topic`, M1-C5); replaces `config.json` `context_hint` in
    /// memory for this run and is never saved.
    pub topic_override: Option<String>,
    /// Optional Obsidian context vault (`--vault`, M2-C6; `"off"` disables); replaces the
    /// `config.json` vault selection in memory for this run and is never saved.
    pub vault_override: Option<String>,
    /// Turns speaker voices off for this run only (`--no-diarize`, M3); never saved.
    pub no_diarize: bool,
    /// Caption engine override for this run only.
    pub stt_override: Option<SttBackend>,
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
        TuiLoopParams {
            options,
            updates_rx,
            on_command,
            backend,
            settings_backend,
            mouse_enabled: true,
            notes_pane: true,
            pane_sizes: PaneSizes::default(),
            tui_config_dir: None,
            keymap: RuntimeKeymap::new_default(),
            speaker_voices: (true, true),
            caption_engines: Default::default(),
        },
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

/// Persists Live-tab pane size preferences to `<data_dir>/tui.json` via
/// [`update_tui_layout_config`], preserving all other keys and refusing to overwrite
/// a corrupt `tui.json` (`say-plan` 3.5).
pub fn persist_layout_config(data_dir: &Path, sizes: PaneSizes) {
    let (notes_width, notes_height, say_height, summary_height, summary_width) =
        sizes.to_optional();
    let layout = TuiLayoutConfig {
        notes_width,
        notes_height,
        say_height,
        summary_height,
        summary_width,
    };
    let _ = update_tui_layout_config(data_dir, &layout);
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

struct OnboardingLoop<'a> {
    first_run: &'a mut dyn FirstRunCaptions,
    settings_backend: &'a mut dyn SettingsBackend,
    state: &'a mut OnboardingState,
    consent_session: Option<Box<dyn ConsentSession>>,
    dirty: bool,
}

impl<'a> OnboardingLoop<'a> {
    fn new(
        first_run: &'a mut dyn FirstRunCaptions,
        settings_backend: &'a mut dyn SettingsBackend,
        state: &'a mut OnboardingState,
    ) -> Self {
        let mut consent_session: Option<Box<dyn ConsentSession>> = None;
        if state.wants_initial_consent_start() {
            match first_run.start_consent() {
                Ok(session) => consent_session = Some(session),
                Err(err) => state.on_consent_start_error(err),
            }
        }
        Self {
            first_run,
            settings_backend,
            state,
            consent_session,
            dirty: true,
        }
    }

    fn take_outcome(&mut self) -> Option<FirstRunOutcome> {
        let outcome = self.state.outcome().cloned()?;
        if let Some(session) = self.consent_session.take() {
            session.finish();
        }
        Some(outcome)
    }

    fn drain_settings_and_tick(&mut self, now: Instant) {
        // 1. Drain async SettingsUpdates (listing, probing, applying).
        for update in self.settings_backend.poll() {
            let (changed, action) = self.state.apply_settings_update(&update, now);
            if changed {
                self.dirty = true;
            }
            if let OnboardingAction::Settings(cmd) = action {
                self.settings_backend.send(cmd);
            }
        }

        // 2. Advance spinner and 500ms ConsentHelper polling.
        let (tick_changed, should_poll_consent) = self.state.tick(now);
        if tick_changed {
            self.dirty = true;
        }
        if should_poll_consent {
            if let Some(ref mut session) = self.consent_session {
                let progress = session.poll();
                let (changed, action) = self.state.on_consent_progress(progress, now);
                if changed {
                    self.dirty = true;
                }
                if action == OnboardingAction::FinishConsent {
                    if let Some(done_session) = self.consent_session.take() {
                        done_session.finish();
                    }
                }
            }
        }
    }

    fn draw_if_dirty(&mut self, live: &mut LiveTerminal) -> Result<(), TuiError> {
        if self.dirty {
            self.state.hit_map_mut().clear();
            live.terminal_mut()
                .draw(|frame| render_onboarding(frame, self.state))?;
            self.dirty = false;
            live.set_mouse_capture(self.state.wants_mouse_capture())?;
        }
        Ok(())
    }

    fn next_poll_wait(&self) -> Duration {
        match self.state.next_deadline() {
            Some(deadline) => deadline
                .saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL),
            None => IDLE_POLL_INTERVAL,
        }
    }

    fn handle_event(&mut self, ev: Event) -> Option<FirstRunOutcome> {
        match ev {
            Event::Key(key) => {
                let (changed, action) = self.state.handle_key(key, Instant::now());
                if changed {
                    self.dirty = true;
                }
                apply_onboarding_action(
                    action,
                    self.first_run,
                    self.settings_backend,
                    self.state,
                    &mut self.consent_session,
                )
            }
            Event::Mouse(mouse) => {
                let (changed, action) = self.state.handle_mouse(mouse, Instant::now());
                if changed {
                    self.dirty = true;
                }
                apply_onboarding_action(
                    action,
                    self.first_run,
                    self.settings_backend,
                    self.state,
                    &mut self.consent_session,
                )
            }
            Event::Paste(text) => {
                if self.state.handle_paste(&text) {
                    self.dirty = true;
                }
                None
            }
            Event::Resize(_, _) => {
                self.dirty = true;
                None
            }
            _ => None,
        }
    }

    fn poll_and_handle_events(
        &mut self,
        wait: Duration,
    ) -> Result<Option<FirstRunOutcome>, TuiError> {
        if !event::poll(wait)? {
            return Ok(None);
        }
        loop {
            let ev = event::read()?;
            if let Some(outcome) = self.handle_event(ev) {
                return Ok(Some(outcome));
            }
            if self.state.outcome().is_some() {
                break;
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
        Ok(None)
    }
}

fn run_onboarding_on_terminal(
    live: &mut LiveTerminal,
    first_run: &mut dyn FirstRunCaptions,
    settings_backend: &mut dyn SettingsBackend,
    state: &mut OnboardingState,
) -> Result<FirstRunOutcome, TuiError> {
    let mut runner = OnboardingLoop::new(first_run, settings_backend, state);
    loop {
        if let Some(outcome) = runner.take_outcome() {
            return Ok(outcome);
        }

        runner.drain_settings_and_tick(Instant::now());

        if let Some(outcome) = runner.take_outcome() {
            return Ok(outcome);
        }

        // 3. Draw only when dirty.
        runner.draw_if_dirty(live)?;

        // 4. Poll terminal events up to earliest deadline or IDLE_POLL_INTERVAL.
        let wait = runner.next_poll_wait();
        if let Some(outcome) = runner.poll_and_handle_events(wait)? {
            return Ok(outcome);
        }
    }
}

struct ClipboardFns {
    copy: fn(&str) -> bool,
    read: fn() -> Option<String>,
}

const SYSTEM_CLIPBOARD: ClipboardFns = ClipboardFns {
    copy: copy_text_to_clipboard,
    read: read_text_from_clipboard,
};

struct ActionRuntime<'a> {
    state: &'a mut TuiState,
    backend: &'a mut dyn SessionBackend,
    settings_backend: &'a mut dyn SettingsBackend,
    on_command: &'a UiCommandSink,
    dirty: &'a mut bool,
    should_quit: &'a mut bool,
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
    let mut rt = ActionRuntime {
        state,
        backend,
        settings_backend,
        on_command,
        dirty,
        should_quit,
    };
    apply_tui_action_with_clipboard(action, &mut rt, SYSTEM_CLIPBOARD);
}

fn apply_tui_action_with_clipboard(
    action: TuiAction,
    rt: &mut ActionRuntime<'_>,
    clipboard: ClipboardFns,
) {
    match action {
        TuiAction::None => {}
        TuiAction::CopyToClipboard(text) => {
            let _ = (clipboard.copy)(&text);
        }
        TuiAction::PasteFromClipboard => {
            if let Some(text) = (clipboard.read)() {
                if rt.state.handle_paste(&text) {
                    *rt.dirty = true;
                }
            }
        }
        TuiAction::Command(cmd) => {
            if cmd == UiCommand::Quit {
                *rt.should_quit = true;
            }
            (rt.on_command)(cmd);
        }
        TuiAction::Session(cmd) => {
            let updates = rt.backend.handle(cmd);
            if rt.state.apply_session_updates(updates) {
                *rt.dirty = true;
            }
        }
        TuiAction::Sessions(cmds) => {
            for cmd in cmds {
                let updates = rt.backend.handle(cmd);
                if rt.state.apply_session_updates(updates) {
                    *rt.dirty = true;
                }
            }
        }
        TuiAction::CommandAndSession(cmd, session_cmd) => {
            if cmd == UiCommand::Quit {
                *rt.should_quit = true;
            }
            (rt.on_command)(cmd);
            let updates = rt.backend.handle(session_cmd);
            if rt.state.apply_session_updates(updates) {
                *rt.dirty = true;
            }
        }
        TuiAction::Settings(cmd) => {
            rt.settings_backend.send(cmd);
        }
    }
}

struct TuiLoopParams {
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    backend: Box<dyn SessionBackend>,
    settings_backend: Box<dyn SettingsBackend>,
    mouse_enabled: bool,
    notes_pane: bool,
    pane_sizes: PaneSizes,
    tui_config_dir: Option<PathBuf>,
    keymap: RuntimeKeymap,
    /// `(saved, running)` `Speaker voices` state (M3).
    speaker_voices: (bool, bool),
    caption_engines: (SttBackend, SttBackend),
}

struct TuiLoopRunner {
    state: TuiState,
    renderer: BoldCurrentRenderer,
    stop_token: Option<StopToken>,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    backend: Box<dyn SessionBackend>,
    settings_backend: Box<dyn SettingsBackend>,
    tui_config_dir: Option<PathBuf>,
    hk_rx: Receiver<HotkeyEvent>,
    tick_scheduler: SessionTickScheduler,
    dirty: bool,
    should_quit: bool,
    loop_err: Option<io::Error>,
}

impl TuiLoopRunner {
    fn new(params: TuiLoopParams) -> (Self, Option<HotkeyHandle>) {
        let TuiLoopParams {
            options,
            updates_rx,
            on_command,
            backend,
            settings_backend,
            mouse_enabled,
            notes_pane,
            pane_sizes,
            tui_config_dir,
            keymap,
            speaker_voices,
            caption_engines,
        } = params;

        let mut state = TuiState::with_theme(current_local_offset(), options.theme);
        state
            .settings
            .set_caption_engines(caption_engines.0, caption_engines.1);
        state.set_mouse_enabled(mouse_enabled);
        state.set_notes_pane(notes_pane);
        state.set_pane_sizes(pane_sizes);
        state.set_keymap(keymap);
        state.set_speaker_voices(speaker_voices.0, speaker_voices.1);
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

        let runner = Self {
            state,
            renderer: BoldCurrentRenderer,
            stop_token: options.stop_token,
            updates_rx,
            on_command,
            backend,
            settings_backend,
            tui_config_dir,
            hk_rx,
            tick_scheduler: SessionTickScheduler::new(),
            dirty: true,
            should_quit: false,
            loop_err: None,
        };
        (runner, hotkey_handle)
    }

    fn is_stopped(&self) -> bool {
        self.stop_token.as_ref().is_some_and(StopToken::is_stopped)
    }

    fn drain_sources(&mut self) {
        // 1. Drain all pending UiUpdates and tap them into SessionBackend (2.2).
        while let Ok(update) = self.updates_rx.try_recv() {
            let session_updates = self.backend.on_ui_update(&update);
            self.state.apply_update(update);
            if let Some(cmd) = self
                .state
                .take_startup_history_request(Timestamp::now_utc())
            {
                (self.on_command)(cmd);
            }
            if let Some(cmd) = self.state.take_annotations_request() {
                (self.on_command)(cmd);
            }
            let _ = self.state.apply_session_updates(session_updates);
            self.dirty = true;
        }

        // 1b. Drain async SettingsUpdates and forward any chained commands (Probed -> Apply).
        for settings_update in self.settings_backend.poll() {
            let (changed, follow_up) = self.state.apply_settings_update(settings_update);
            if changed {
                self.dirty = true;
            }
            if let Some(next_cmd) = follow_up {
                self.settings_backend.send(next_cmd);
            }
        }

        // 2. Drain global hotkey events.
        while let Ok(hk_evt) = self.hk_rx.try_recv() {
            match hk_evt {
                HotkeyEvent::Triggered => {
                    if let Some(cmd) = self.state.trigger_reply_request() {
                        (self.on_command)(cmd);
                    }
                }
                HotkeyEvent::Failed => {
                    if !self.state.hotkey_failed() {
                        self.state.mark_hotkey_failed();
                        self.dirty = true;
                    }
                }
            }
        }
    }

    fn advance_timers(&mut self, now: Instant) {
        // 3. Advance local UI timers and (only when wants_tick()) SessionBackend at <= 4 Hz.
        if self.state.tick(now) {
            self.dirty = true;
        }
        if self
            .tick_scheduler
            .poll(self.backend.as_mut(), &mut self.state, now)
        {
            self.dirty = true;
        }
    }

    fn draw_if_dirty(&mut self, live: &mut LiveTerminal) -> bool {
        // 4. Redraw ONLY when state, size, or active timer changed (docs/session-plan.md 2.2).
        if !self.dirty {
            return true;
        }
        self.state.hit_map_mut().clear();
        if let Err(err) = live
            .terminal_mut()
            .draw(|frame| render_tui(frame, &mut self.state, &self.renderer))
        {
            self.loop_err = Some(err);
            return false;
        }
        self.dirty = false;
        if let Err(err) = live.set_mouse_capture(self.state.wants_mouse_capture()) {
            self.loop_err = Some(err);
            return false;
        }
        true
    }

    fn next_poll_wait(&self) -> Duration {
        let earliest = match (
            self.state.next_timer_deadline(),
            self.tick_scheduler.next_deadline(),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        match earliest {
            Some(deadline) => deadline
                .saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL),
            None => IDLE_POLL_INTERVAL,
        }
    }

    fn handle_input_outcome(&mut self, changed: bool, action: TuiAction) {
        if changed {
            self.dirty = true;
        }
        if let Some(visible) = self.state.take_pending_notes_pane_save() {
            if let Some(ref dir) = self.tui_config_dir {
                persist_notes_pane_config(dir, visible);
            }
        }
        if let Some(sizes) = self.state.take_pending_layout_save() {
            if let Some(ref dir) = self.tui_config_dir {
                persist_layout_config(dir, sizes);
            }
        }
        if let (Some(dir), Some((previous, backend))) = (
            &self.tui_config_dir,
            self.state.settings.take_caption_engine_save(),
        ) {
            if let Err(err) = save_stt_backend(dir, backend) {
                self.state.settings.saved_engine = previous;
                self.state.settings.alert = Some(crate::state::AlertLine {
                    text: format!("Could not save caption engine: {err}"),
                    is_error: true,
                    is_raw: false,
                });
            }
        }
        if let Some(on) = self.state.take_pending_speaker_voices_save() {
            if let Some(ref dir) = self.tui_config_dir {
                if let Err(err) = save_speaker_diarization(dir, on) {
                    log::warn!(target: "rtt_tui", "could not save speaker_diarization: {err}");
                }
            }
        }
        apply_tui_action(
            action,
            &mut self.state,
            self.backend.as_mut(),
            self.settings_backend.as_mut(),
            &self.on_command,
            &mut self.dirty,
            &mut self.should_quit,
        );
    }

    fn handle_terminal_event(&mut self, ev: Event) {
        match ev {
            Event::Key(key) => {
                let (changed, action) = self.state.handle_key(key, Instant::now());
                self.handle_input_outcome(changed, action);
            }
            Event::Mouse(mouse) => {
                let (changed, action) = self.state.handle_mouse(mouse, Instant::now());
                self.handle_input_outcome(changed, action);
            }
            Event::Paste(text) => {
                if self.state.handle_paste(&text) {
                    self.dirty = true;
                }
            }
            Event::Resize(_, _) => {
                self.state.cancel_splitter_drag();
                self.state.cancel_selection_drag();
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn poll_and_handle_events(&mut self, wait: Duration) -> bool {
        match event::poll(wait) {
            Ok(true) => {
                // Drain all immediately ready terminal events before next redraw.
                loop {
                    match event::read() {
                        Ok(ev) => self.handle_terminal_event(ev),
                        Err(err) => {
                            self.loop_err = Some(err);
                            self.should_quit = true;
                            break;
                        }
                    }

                    if self.should_quit {
                        break;
                    }
                    match event::poll(Duration::ZERO) {
                        Ok(true) => continue,
                        Ok(false) => break,
                        Err(err) => {
                            self.loop_err = Some(err);
                            self.should_quit = true;
                            break;
                        }
                    }
                }
                true
            }
            Ok(false) => true,
            Err(err) => {
                self.loop_err = Some(err);
                false
            }
        }
    }
}

fn run_tui_loop_on_terminal(mut live: LiveTerminal, params: TuiLoopParams) -> Result<(), TuiError> {
    let (mut runner, hotkey_handle) = TuiLoopRunner::new(params);

    while !runner.should_quit {
        if runner.is_stopped() {
            break;
        }
        runner.drain_sources();
        runner.advance_timers(Instant::now());
        if !runner.draw_if_dirty(&mut live) {
            break;
        }
        let wait = runner.next_poll_wait();
        if !runner.poll_and_handle_events(wait) {
            break;
        }
    }

    if let Some(handle) = hotkey_handle {
        handle.stop_and_join();
    }

    // Finalize session (stop recording, unload player, flush transcript) before engine shutdown.
    let _ = runner.backend.shutdown();

    // Ensure Quit is always emitted on exit (including external stop token or error).
    (runner.on_command)(UiCommand::Quit);

    let restore_res = live.restore();
    if let Some(err) = runner.loop_err {
        return Err(TuiError::Io(err));
    }
    restore_res?;
    Ok(())
}

fn run_first_run_phase(
    backend: SttBackend,
    data_dir: &Path,
    theme: Theme,
    settings_controller: &mut dyn SettingsBackend,
    effective_mode_override: &mut Option<WorkMode>,
    startup_notices: &mut Vec<String>,
) -> Result<Option<LiveTerminal>, TuiError> {
    // 2.2 / U-1: run only needed first-run steps BEFORE starting AssembledRuntime so Live Captions
    // consent runs visibly prior to hidden caption capture, and Ctrl+C exits cleanly.
    let mut first_run = SystemFirstRunCaptions;
    let availability = if backend.is_streaming() {
        rtt_runtime::app::LiveCaptionsAvailability::Ready
    } else {
        first_run.availability()
    };
    let status = settings_controller.status();
    let has_key = status.key.is_some() || soniox_translates(backend, &status);
    let initial_mouse = load_tui_config(data_dir).config.mouse;
    let mut onboarding = OnboardingState::new(availability, has_key, theme, Instant::now());
    onboarding.set_mouse_enabled(initial_mouse);

    if !onboarding.needs_ui() {
        return Ok(Some(LiveTerminal::enter()?));
    }

    let mut live = LiveTerminal::enter()?;
    match run_onboarding_on_terminal(
        &mut live,
        &mut first_run,
        settings_controller,
        &mut onboarding,
    ) {
        Ok(FirstRunOutcome::Quit) => {
            live.restore()?;
            Ok(None)
        }
        Ok(FirstRunOutcome::Proceed {
            record_only,
            startup_notices: notices,
        }) => {
            if record_only {
                // L-5: one-shot RecordOnly for this run; never persisted to tui.json.
                *effective_mode_override = Some(WorkMode::RecordOnly);
            }
            startup_notices.extend(notices);
            Ok(Some(live))
        }
        Err(err) => {
            let _ = live.restore();
            Err(err)
        }
    }
}

fn build_caption_source_factory(
    deps: StreamingCaptionDeps,
    gate: Arc<rtt_runtime::SharedEngineGate>,
    make_caption_source: impl Fn(
            &Config,
            Arc<dyn Clock>,
            Arc<MicCaptionsSwitch>,
            Arc<CaptionLocaleSwitch>,
        ) -> Box<dyn CaptionSource>
        + Send
        + 'static,
) -> Box<dyn Fn() -> Box<dyn CaptionSource> + Send> {
    Box::new(move || {
        build_streaming_caption_source(&deps, &gate).unwrap_or_else(|| {
            make_caption_source(
                &deps.config,
                Arc::clone(&deps.clock),
                gate.mic_switch(),
                gate.locale_switch(),
            )
        })
    })
}

fn build_command_forwarder() -> (Arc<Mutex<Option<UiCommandSink>>>, UiCommandSink) {
    let cmd_slot: Arc<Mutex<Option<UiCommandSink>>> = Arc::new(Mutex::new(None));
    let cmd_forwarder = Arc::clone(&cmd_slot);
    let on_command: UiCommandSink = Box::new(move |cmd: UiCommand| {
        if let Ok(guard) = cmd_forwarder.lock() {
            if let Some(ref sink) = *guard {
                sink(cmd);
            }
        }
    });
    (cmd_slot, on_command)
}

fn apply_reply_override(
    backend: &rtt_core::SharedReplyBackend,
    target: crate::cli::ReplyOverride,
) -> io::Result<()> {
    use crate::cli::ReplyOverride;
    let resolved = match target {
        ReplyOverride::Api => rtt_core::ReplyBackend::Api,
        ReplyOverride::Cli {
            agent,
            selector,
            cwd,
            tool_mode,
        } => rtt_runtime::app::resolve_cli_reply_target(
            agent,
            selector,
            cwd.as_deref(),
            tool_mode,
            &rtt_core::CancelToken::new(),
        )
        .map_err(|e| {
            io::Error::other(format!("Cannot select {} reply coach: {e}", agent.label()))
        })?,
    };
    backend.set(resolved);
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
    let mut prepared_asm = prepare_assembly(data_dir, key_store.as_ref(), key_source.clone());
    prepared_asm.assembly.clock = Arc::clone(&clock);

    if let Some(target) = launch.reply_override {
        apply_reply_override(&prepared_asm.reply_backend, target)?;
    }

    // 3.4 wiring: construct SettingsController BEFORE starting the runtime so first-run steps
    // can configure API keys and models prior to launching live captions and the pipeline.
    let mut settings_controller = new_settings_controller(
        data_dir,
        &prepared_asm,
        Arc::clone(&key_store),
        key_source.clone(),
    )
    .with_soniox_key_store(
        Arc::new(SonioxCredentialStore),
        prepared_asm.soniox_key.clone(),
        prepared_asm.soniox_key_hint,
    );
    let mut assembly_cfg = prepared_asm.assembly;
    let shared_prices = prepared_asm.shared_prices;
    let saved_backend = assembly_cfg.config.stt_backend;
    let running_backend = launch.stt_override.unwrap_or(saved_backend);
    assembly_cfg.config.stt_backend = running_backend;
    let caption_engines = (saved_backend, running_backend);
    if let Some(topic) = launch.topic_override {
        assembly_cfg.config.context_hint = topic;
    }
    if let Some(vault) = launch.vault_override.as_deref() {
        assembly_cfg.vault_context =
            build_obsidian_context_source(&assembly_cfg.config, Some(vault));
    }
    if launch.no_diarize {
        assembly_cfg.speaker_embedder = None;
        assembly_cfg.speaker_profiles = None;
    }
    log::info!(
        target: "rtt_tui",
        "prompt context (has_topic={}, glossary_entries={}, has_vault_context={})",
        !assembly_cfg.config.context_hint.trim().is_empty(),
        assembly_cfg.glossary.len(),
        assembly_cfg.vault_context.is_some()
    );

    let mut effective_mode_override = launch.mode_override;
    let Some(live_terminal) = run_first_run_phase(
        running_backend,
        data_dir,
        launch.theme,
        &mut settings_controller,
        &mut effective_mode_override,
        &mut assembly_cfg.startup_notices,
    )?
    else {
        return Ok(());
    };

    let prepared = prepare_tui_session_with_overrides(
        data_dir,
        TuiSessionOverrides {
            mode: effective_mode_override,
            mic: launch.mic_override,
            to: launch.to_override,
            from: launch
                .from_override
                .filter(|_| !running_backend.is_streaming()),
            play_file: launch.play_file,
        },
        system_session_deps(Arc::clone(&clock)),
    );
    assembly_cfg.startup_notices.extend(prepared.config_notices);
    // The gate holds the one live flag that captions, the pipeline and Settings share.
    prepared
        .gate
        .set_soniox_native_translate(prepared_asm.soniox_native_translate.load(Ordering::Acquire));
    assembly_cfg.soniox_native_translate = prepared.gate.soniox_native_translate_arc();
    let loaded_tui = load_tui_config(data_dir);
    let keymap_loaded = RuntimeKeymap::from_overrides(&loaded_tui.config.keys);
    assembly_cfg.startup_notices.extend(keymap_loaded.notices);
    let initial_pane_sizes = PaneSizes::from_optional(
        loaded_tui.config.layout.notes_width,
        loaded_tui.config.layout.notes_height,
        loaded_tui.config.layout.say_height,
        loaded_tui.config.layout.summary_height,
        loaded_tui.config.layout.summary_width,
    );

    let openai_key = if running_backend == SttBackend::OpenAi {
        prepared_asm
            .openai_stt_key
            .or_else(|| resolve_openai_stt_key(key_store.as_ref(), &key_source))
    } else {
        None
    };
    let source_factory = build_caption_source_factory(
        StreamingCaptionDeps {
            config: assembly_cfg.config.clone(),
            glossary: assembly_cfg.glossary.clone(),
            openai_key,
            soniox_key: prepared_asm.soniox_key,
            diarize: assembly_cfg.speaker_embedder.is_some(),
            conn_ids: Arc::default(),
            clock,
        },
        Arc::clone(&prepared.gate),
        make_caption_source,
    );

    let tui_options = TuiOptions {
        hotkey: assembly_cfg.config.hotkey.clone(),
        enable_hotkey: true,
        stop_token: None,
        theme: launch.theme,
        sessions_dir_display: prepared.sessions_dir_display,
        last_open_dir: prepared.last_open_dir,
        initial_session_updates: prepared.initial_session_updates,
    };

    let speaker_voices = (
        assembly_cfg.config.speaker_diarization,
        assembly_cfg.speaker_embedder.is_some(),
    );
    let (cmd_slot, on_command) = build_command_forwarder();
    let (tui_sink, updates_rx) = TuiSink::channel();
    let shared_ui_sink: Arc<dyn UiSink> = Arc::new(tui_sink);

    let (runtime, command_sink) = match AssembledRuntime::start_gated_with_prices(
        assembly_cfg,
        source_factory,
        shared_ui_sink,
        Arc::clone(&prepared.gate),
        shared_prices,
    ) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = live_terminal.restore();
            return Err(TuiError::Io(err));
        }
    };
    let settings_controller = settings_controller
        .with_soniox_native_flag(prepared.gate.soniox_native_translate_arc())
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
        TuiLoopParams {
            options: tui_options,
            updates_rx,
            on_command,
            backend: Box::new(prepared.controller),
            settings_backend: Box::new(settings_controller),
            mouse_enabled: prepared.mouse_enabled,
            notes_pane: prepared.notes_pane,
            pane_sizes: initial_pane_sizes,
            tui_config_dir: Some(data_dir.to_path_buf()),
            keymap: keymap_loaded.keymap,
            speaker_voices,
            caption_engines,
        },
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
    fn reply_override_updates_only_the_shared_target_and_fails_before_startup() {
        use crate::cli::ReplyOverride;
        use rtt_core::{CliAgentKind, CliToolMode, ReplyBackend, SharedReplyBackend};
        let saved = ReplyBackend::CliSession {
            agent: CliAgentKind::Claude,
            session_id: "demo".into(),
            session_path: None,
            cwd: None,
            label: "RTT".into(),
            tool_mode: CliToolMode::NoTools,
        };
        let shared = SharedReplyBackend::new(saved.clone());
        let err = apply_reply_override(
            &shared,
            ReplyOverride::Cli {
                agent: CliAgentKind::Pi,
                selector: rtt_runtime::app::SessionSelector::Id("invalid id".into()),
                cwd: None,
                tool_mode: CliToolMode::NoTools,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("Cannot select Pi reply coach"));
        assert_eq!(shared.get(), saved);
        apply_reply_override(&shared, ReplyOverride::Api).unwrap();
        assert_eq!(shared.get(), ReplyBackend::Api);
        assert!(saved.is_cli());
    }

    #[test]
    fn streaming_gate_reopens_without_invoking_live_captions() {
        for stt_backend in [SttBackend::OpenAi, SttBackend::Soniox] {
            let factory = build_caption_source_factory(
                StreamingCaptionDeps {
                    config: Config {
                        stt_backend,
                        ..Config::default()
                    },
                    glossary: Vec::new(),
                    openai_key: None,
                    soniox_key: rtt_session_core::SharedSonioxKey::default(),
                    diarize: true,
                    conn_ids: Arc::default(),
                    clock: Arc::new(SystemClock),
                },
                Arc::new(rtt_runtime::SharedEngineGate::default()),
                |_, _, _, _| panic!("streaming invoked the Live Captions factory"),
            );
            drop(factory());
            drop(factory());
        }
    }

    #[test]
    fn soniox_key_replaces_the_llm_key_only_for_native_soniox_translation() {
        let mut status = NoopSettingsBackend.status();
        assert!(!soniox_translates(SttBackend::Soniox, &status));
        status.soniox_key = Some(rtt_session_core::SonioxKeyHint {
            last4: "9876".to_string(),
            origin: rtt_core::KeyOrigin::Stored,
        });
        assert!(soniox_translates(SttBackend::Soniox, &status));
        assert!(!soniox_translates(SttBackend::OpenAi, &status));
        status.soniox_native_translate = false;
        assert!(!soniox_translates(SttBackend::Soniox, &status));
    }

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

    #[test]
    fn apply_onboarding_action_covers_consent_settings_and_quit_paths() {
        use crate::fake_backend::{FakeFirstRunCaptions, FakeSettingsBackend};
        use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
        use std::sync::atomic::Ordering;

        let t0 = Instant::now();
        let mut first_run = FakeFirstRunCaptions::new(LiveCaptionsAvailability::NeedsConsent)
            .with_consent_steps(vec![ConsentProgress::WaitingForUser]);
        let finish_counter = first_run.finish_counter();
        let mut settings = FakeSettingsBackend::without_key();
        let mut state = OnboardingState::new(
            LiveCaptionsAvailability::NeedsConsent,
            false,
            Theme::Plain,
            t0,
        );
        let mut consent_session: Option<Box<dyn ConsentSession>> = None;

        // None does nothing.
        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::None,
                &mut first_run,
                &mut settings,
                &mut state,
                &mut consent_session,
            ),
            None
        );
        assert!(consent_session.is_none());

        // StartConsent opens session; a second StartConsent finishes the old one first.
        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::StartConsent,
                &mut first_run,
                &mut settings,
                &mut state,
                &mut consent_session,
            ),
            None
        );
        assert!(consent_session.is_some());
        assert_eq!(finish_counter.load(Ordering::SeqCst), 0);

        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::StartConsent,
                &mut first_run,
                &mut settings,
                &mut state,
                &mut consent_session,
            ),
            None
        );
        assert!(consent_session.is_some());
        assert_eq!(finish_counter.load(Ordering::SeqCst), 1);

        // Settings forwards command.
        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::Settings(SettingsCommand::Refresh),
                &mut first_run,
                &mut settings,
                &mut state,
                &mut consent_session,
            ),
            None
        );
        assert_eq!(settings.commands(), &[SettingsCommand::Refresh]);

        // Quit finishes active consent session, sends SettingsCommand::Cancel, and returns Quit.
        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::Quit,
                &mut first_run,
                &mut settings,
                &mut state,
                &mut consent_session,
            ),
            Some(FirstRunOutcome::Quit)
        );
        assert!(consent_session.is_none());
        assert_eq!(finish_counter.load(Ordering::SeqCst), 2);
        assert_eq!(
            settings.commands(),
            &[SettingsCommand::Refresh, SettingsCommand::Cancel]
        );

        // StartConsent error records error on state without storing a session.
        let mut failing_first_run =
            FakeFirstRunCaptions::new(LiveCaptionsAvailability::NeedsConsent)
                .with_start_error("spawn error");
        let mut err_state = OnboardingState::new(
            LiveCaptionsAvailability::NeedsConsent,
            false,
            Theme::Plain,
            t0,
        );
        assert_eq!(
            apply_onboarding_action(
                OnboardingAction::StartConsent,
                &mut failing_first_run,
                &mut settings,
                &mut err_state,
                &mut consent_session,
            ),
            None
        );
        assert!(consent_session.is_none());
        assert!(matches!(
            err_state.step(),
            crate::onboarding::OnboardingStep::LiveCaptionsConsent {
                progress: ConsentProgress::Closed,
                error: Some(ref msg),
                ..
            } if msg == "spawn error"
        ));
    }

    #[test]
    fn apply_tui_action_routes_commands_sessions_and_settings_in_order() {
        use crate::fake_backend::FakeSettingsBackend;

        let mut backend = FakeSessionBackend::new_demo();
        let mut settings = FakeSettingsBackend::with_stored_key();
        let mut state = TuiState::new(UtcOffset::UTC);
        let _ = state.apply_session_updates(backend.snapshot());

        let sent_cmds: Arc<Mutex<Vec<UiCommand>>> = Arc::new(Mutex::new(Vec::new()));
        let sent_cmds_clone = Arc::clone(&sent_cmds);
        let on_command: UiCommandSink = Box::new(move |cmd| {
            sent_cmds_clone.lock().unwrap().push(cmd);
        });

        let mut dirty = false;
        let mut should_quit = false;

        apply_tui_action(
            TuiAction::None,
            &mut state,
            &mut backend,
            &mut settings,
            &on_command,
            &mut dirty,
            &mut should_quit,
        );
        assert!(!dirty && !should_quit);

        apply_tui_action(
            TuiAction::Command(UiCommand::RequestSummary),
            &mut state,
            &mut backend,
            &mut settings,
            &on_command,
            &mut dirty,
            &mut should_quit,
        );
        assert!(!should_quit);
        assert_eq!(*sent_cmds.lock().unwrap(), vec![UiCommand::RequestSummary]);

        apply_tui_action(
            TuiAction::Session(SessionCommand::ToggleRecording),
            &mut state,
            &mut backend,
            &mut settings,
            &on_command,
            &mut dirty,
            &mut should_quit,
        );
        assert!(dirty);
        assert!(state.recording_badge().is_some());

        dirty = false;
        apply_tui_action(
            TuiAction::Settings(SettingsCommand::Refresh),
            &mut state,
            &mut backend,
            &mut settings,
            &on_command,
            &mut dirty,
            &mut should_quit,
        );
        assert_eq!(settings.commands(), &[SettingsCommand::Refresh]);

        apply_tui_action(
            TuiAction::CommandAndSession(UiCommand::Quit, SessionCommand::ToggleRecording),
            &mut state,
            &mut backend,
            &mut settings,
            &on_command,
            &mut dirty,
            &mut should_quit,
        );
        assert!(should_quit);
        assert!(dirty);
        assert!(state.recording_badge().is_none());
        assert_eq!(
            *sent_cmds.lock().unwrap(),
            vec![UiCommand::RequestSummary, UiCommand::Quit]
        );
    }

    #[test]
    fn persist_notes_pane_config_writes_valid_and_preserves_corrupt_file() {
        let dir = std::env::temp_dir().join(format!(
            "rtt-runner-pin-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        persist_notes_pane_config(&dir, false);
        let loaded = load_tui_config(&dir);
        assert!(!loaded.config.notes_pane);
        assert!(loaded.notices.is_empty());

        let corrupt = "{ not valid json";
        std::fs::write(dir.join("tui.json"), corrupt).expect("write corrupt tui.json");
        persist_notes_pane_config(&dir, true);
        let after = std::fs::read_to_string(dir.join("tui.json")).expect("read tui.json");
        assert_eq!(after, corrupt, "corrupt tui.json must never be overwritten");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_tui_action_paste_from_clipboard_reads_and_pastes_into_say() {
        use crate::fake_backend::FakeSettingsBackend;

        let mut backend = FakeSessionBackend::new_demo();
        let mut settings = FakeSettingsBackend::with_stored_key();
        let mut state = TuiState::new(UtcOffset::UTC);
        let _ = state.apply_session_updates(backend.snapshot());
        assert_eq!(state.live_focus(), crate::state::LiveFocus::Translation);

        let on_command: UiCommandSink = Box::new(|_| {});
        let mut dirty = false;
        let mut should_quit = false;

        fn fake_copy(_: &str) -> bool {
            true
        }
        fn fake_read() -> Option<String> {
            Some("Line 1\r\nLine 2\nLine 3".to_string())
        }
        fn fake_read_none() -> Option<String> {
            None
        }

        {
            let mut rt = ActionRuntime {
                state: &mut state,
                backend: &mut backend,
                settings_backend: &mut settings,
                on_command: &on_command,
                dirty: &mut dirty,
                should_quit: &mut should_quit,
            };
            apply_tui_action_with_clipboard(
                TuiAction::PasteFromClipboard,
                &mut rt,
                ClipboardFns {
                    copy: fake_copy,
                    read: fake_read_none,
                },
            );
        }
        assert!(!dirty);
        assert_eq!(state.say_input(), "");
        assert_eq!(state.live_focus(), crate::state::LiveFocus::Translation);

        {
            let mut rt = ActionRuntime {
                state: &mut state,
                backend: &mut backend,
                settings_backend: &mut settings,
                on_command: &on_command,
                dirty: &mut dirty,
                should_quit: &mut should_quit,
            };
            apply_tui_action_with_clipboard(
                TuiAction::PasteFromClipboard,
                &mut rt,
                ClipboardFns {
                    copy: fake_copy,
                    read: fake_read,
                },
            );
        }
        assert!(dirty);
        assert!(!should_quit);
        assert_eq!(state.live_focus(), crate::state::LiveFocus::Say);
        assert_eq!(state.say_input(), "Line 1 Line 2 Line 3");
    }
}
