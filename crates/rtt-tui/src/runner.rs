//! Main-thread event loop, non-blocking [`TuiSink`], single-threaded [`SessionBackend`]
//! integration (session-plan.md 2.2), global hotkey wiring, and runtime assembly for `rtt-tui`.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event};
use rtt_core::{CaptionSource, Config, StopToken, UiCommand, UiCommandSink, UiSink, UiUpdate};
use rtt_llm::KeySource;
use rtt_runtime::assembly::{prepare_assembly, AssembledRuntime};
use rtt_session_core::{
    PlayerStatus, RecordingStatus, SessionBackend, SessionCommand, SessionUpdate, WorkMode,
};
use rtt_uicommon::clipboard::copy_text_to_clipboard;
use rtt_uicommon::format::current_local_offset;
use rtt_uicommon::hotkey::HotkeyHandle;

use crate::current_renderer::BoldCurrentRenderer;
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
            SessionUpdate::Recording(RecordingStatus::Idle),
            SessionUpdate::List(Vec::new()),
            SessionUpdate::Player(PlayerStatus::Closed),
        ]
    }

    fn shutdown(&mut self) -> Vec<SessionUpdate> {
        Vec::new()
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
}

impl Default for TuiOptions {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+r".to_string(),
            enable_hotkey: true,
            stop_token: None,
            theme: Theme::Plain,
            sessions_dir_display: String::new(),
        }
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
/// (`q` / `Q` / `ㅂ` / `Ctrl+C`) or `options.stop_token` is triggered.
///
/// Shutdown order: `backend.shutdown()` runs before `on_command(UiCommand::Quit)` and terminal
/// restoration so active recordings are finalized cleanly.
pub fn run_tui_loop_with_backend(
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
    mut backend: Box<dyn SessionBackend>,
) -> Result<(), TuiError> {
    let mut live = LiveTerminal::enter()?;
    let mut state = TuiState::with_theme(current_local_offset(), options.theme);
    if !options.sessions_dir_display.is_empty() {
        state.set_sessions_dir_display(options.sessions_dir_display);
    }
    let _ = state.apply_session_updates(backend.snapshot());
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
            if let Err(err) = live
                .terminal_mut()
                .draw(|frame| render_tui(frame, &mut state, &renderer))
            {
                loop_err = Some(err);
                break;
            }
            dirty = false;
        }

        // 5. Wait for keyboard/resize events up to IDLE_POLL_INTERVAL (or earlier deadline).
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
                            match action {
                                TuiAction::None => {}
                                TuiAction::CopyToClipboard(text) => {
                                    let _ = copy_text_to_clipboard(&text);
                                }
                                TuiAction::Command(cmd) => {
                                    if cmd == UiCommand::Quit {
                                        should_quit = true;
                                    }
                                    on_command(cmd);
                                }
                                TuiAction::Session(cmd) => {
                                    let updates = backend.handle(cmd);
                                    if state.apply_session_updates(updates) {
                                        dirty = true;
                                    }
                                }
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

/// Runs the complete RTT terminal application on the main thread using the shared
/// `rtt-runtime` assembly (`prepare_assembly` + `AssembledRuntime::start`).
///
/// Startup and shutdown order matches `rtt-app`:
/// - Startup: pipeline first, captions second.
/// - Shutdown: stop requested, captions joined first, pipeline joined second.
pub fn run_tui_app(
    data_dir: &Path,
    key_source: KeySource,
    theme: Theme,
    make_caption_source: impl FnOnce(&Config) -> Box<dyn CaptionSource>,
) -> Result<(), TuiError> {
    let assembly_cfg = prepare_assembly(data_dir, key_source);
    let caption_source = make_caption_source(&assembly_cfg.config);
    let tui_options = TuiOptions {
        hotkey: assembly_cfg.config.hotkey.clone(),
        enable_hotkey: true,
        stop_token: None,
        theme,
        sessions_dir_display: String::new(),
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

    let (runtime, command_sink) =
        AssembledRuntime::start(assembly_cfg, caption_source, shared_ui_sink)?;
    if let Ok(mut guard) = cmd_slot.lock() {
        *guard = Some(command_sink);
    }

    let tui_result = run_tui_loop(tui_options, updates_rx, on_command);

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
