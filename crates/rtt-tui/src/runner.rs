//! Main-thread event loop, non-blocking [`TuiSink`], global hotkey wiring, and full runtime
//! assembly for `rtt-tui` (docs/tui-plan.md 3.5–3.7).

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
}

impl Default for TuiOptions {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+r".to_string(),
            enable_hotkey: true,
            stop_token: None,
            theme: Theme::Plain,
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

/// Runs the interactive terminal event loop on the calling (main) thread until the user quits
/// (`q` / `Q` / `ㅂ` / `Ctrl+C`) or `options.stop_token` is triggered.
///
/// Guarantees terminal restoration on normal exit, error return, and panic unwind, and joins
/// the global hotkey thread before returning.
pub fn run_tui_loop(
    options: TuiOptions,
    updates_rx: Receiver<UiUpdate>,
    on_command: UiCommandSink,
) -> Result<(), TuiError> {
    let mut live = LiveTerminal::enter()?;
    let mut state = TuiState::with_theme(current_local_offset(), options.theme);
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

        // 1. Drain all pending UiUpdates.
        while let Ok(update) = updates_rx.try_recv() {
            state.apply_update(update);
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

        // 3. Check 1-second "복사됨" expiration timer.
        let now = Instant::now();
        if state.tick(now) {
            dirty = true;
        }

        // 4. Redraw ONLY when state, size, or timer changed (docs/tui-plan.md 3.6).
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

        // 5. Wait for keyboard/resize events up to IDLE_POLL_INTERVAL (or earlier timer expiry).
        let wait = match state.next_timer_deadline() {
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
