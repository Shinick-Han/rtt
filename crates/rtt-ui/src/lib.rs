#![warn(missing_docs)]

//! Slint-based Windows GUI for RTT (section 7.3).
//!
//! This crate depends only on [`rtt_core`] UI contracts (`UiUpdate`, `UiCommand`, `UiSink`,
//! `UiCommandSink`, `Config`) and owns:
//! - The always-on-top dark Slint window (software renderer, Malgun Gothic).
//! - The virtualized caption/translation history panel with sticky bottom auto-scroll.
//! - The reply suggestion panel, cost/status summary, and draggable pane splitter.
//! - The thread-safe [`SlintUiSink`] bridge.
//! - The dedicated Win32 global hotkey thread (`RegisterHotKey`).
//! - Window position, size, and split-ratio persistence (`window.json`).

mod bridge;
mod format;
mod history;
mod hotkey;
mod window_state;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    Config, LogEntry, ReplyState, StatsSnapshot, StopToken, UiCommand, UiCommandSink, UiUpdate,
};
use slint::{
    CloseRequestResponse, ComponentHandle, LogicalSize, Model, PhysicalPosition, SharedString,
    Timer, VecModel, WindowPosition, WindowSize,
};
use thiserror::Error;
use time::UtcOffset;

use crate::bridge::UiBridge;
use crate::format::{
    current_local_offset, format_cost_line, format_entry, format_reply_button, format_reply_state,
    format_source_banner, format_status_line, FormattedReply,
};
use crate::history::{HistoryIndex, UpsertAction};
use crate::hotkey::HotkeyHandle;
use crate::window_state::{
    default_window_state_path, enumerate_monitor_work_areas, load_window_state, save_window_state,
    WindowState,
};

pub use crate::bridge::SlintUiSink;

#[allow(missing_docs, clippy::all)]
mod generated {
    slint::include_modules!();
}

use crate::generated::{HistoryRow, MainWindow, ReplyOption};

/// Errors returned while creating or running the RTT UI.
#[derive(Debug, Error)]
pub enum UiError {
    /// Slint platform or windowing backend error.
    #[error("UI platform error: {0}")]
    Platform(#[from] slint::PlatformError),
}

/// Configuration options for creating the RTT window.
#[derive(Debug, Clone)]
pub struct UiOptions {
    /// Whether the window stays above normal windows (`always-on-top`).
    pub always_on_top: bool,
    /// Global hotkey chord (e.g. `"ctrl+alt+r"`).
    pub hotkey: String,
    /// Path to `window.json` for saving/restoring geometry and split ratio.
    ///
    /// When `None`, defaults to `%LOCALAPPDATA%\RTT\window.json` if `LOCALAPPDATA` is set.
    pub window_state_path: Option<PathBuf>,
    /// Whether to disable global hotkey registration (useful for isolated demos/tests).
    pub enable_hotkey: bool,
}

impl Default for UiOptions {
    fn default() -> Self {
        Self {
            always_on_top: true,
            hotkey: "ctrl+alt+r".to_string(),
            window_state_path: default_window_state_path(),
            enable_hotkey: true,
        }
    }
}

impl UiOptions {
    /// Builds [`UiOptions`] from an application [`Config`] and an optional data directory
    /// containing `window.json`.
    #[must_use]
    pub fn from_config(config: &Config, data_dir: Option<&Path>) -> Self {
        let window_state_path = data_dir
            .map(|dir| dir.join("window.json"))
            .or_else(default_window_state_path);
        Self {
            always_on_top: config.always_on_top,
            hotkey: config.hotkey.clone(),
            window_state_path,
            enable_hotkey: true,
        }
    }
}

/// Creates a paired thread-safe [`SlintUiSink`] and runnable [`UiApp`].
///
/// Typical integration in `rtt-app`:
/// 1. Call `let (ui_sink, ui_app) = create_ui(options, on_command);`
/// 2. Pass `Box::new(ui_sink)` (or `Arc::new(ui_sink)`) to the pipeline thread.
/// 3. Call `ui_app.run()?;` on the main thread (blocks until window close).
#[must_use]
pub fn create_ui(options: UiOptions, on_command: UiCommandSink) -> (SlintUiSink, UiApp) {
    let app = UiApp::new(options, on_command);
    let sink = app.sink();
    (sink, app)
}

/// Owns the RTT Slint window configuration and runs the GUI event loop on the main thread.
pub struct UiApp {
    options: UiOptions,
    on_command: Arc<Mutex<UiCommandSink>>,
    bridge: Arc<UiBridge>,
}

impl UiApp {
    /// Constructs a new [`UiApp`] without creating the native window yet.
    #[must_use]
    pub fn new(options: UiOptions, on_command: UiCommandSink) -> Self {
        Self {
            options,
            on_command: Arc::new(Mutex::new(on_command)),
            bridge: UiBridge::new(),
        }
    }

    /// Returns a cloneable, non-blocking [`SlintUiSink`] targeting this window.
    #[must_use]
    pub fn sink(&self) -> SlintUiSink {
        SlintUiSink::new(self.bridge.clone())
    }

    /// Creates and shows the RTT window, starts the global hotkey listener, and runs the Slint
    /// event loop on the calling (main) thread until the window closes.
    ///
    /// On exit:
    /// - Stops and joins the global hotkey thread within 500ms.
    /// - Saves `window.json` once.
    /// - Emits [`UiCommand::Quit`] to `on_command`.
    pub fn run(self) -> Result<(), UiError> {
        let window = MainWindow::new()?;
        let local_offset = current_local_offset();

        // Restore persisted geometry before showing the window.
        let initial_state = self
            .options
            .window_state_path
            .as_deref()
            .map(load_window_state)
            .unwrap_or_default();
        let monitors = enumerate_monitor_work_areas();
        let scale = window.window().scale_factor();
        let restored = initial_state
            .clone()
            .validated_for_monitors(scale, &monitors);

        window.set_window_always_on_top(self.options.always_on_top);
        window.set_button_text(SharedString::from(format_reply_button(
            &self.options.hotkey,
        )));
        window.set_split_ratio(restored.split_ratio);
        window
            .window()
            .set_size(WindowSize::Logical(LogicalSize::new(
                restored.width,
                restored.height,
            )));
        if let (Some(x), Some(y)) = (restored.x, restored.y) {
            window
                .window()
                .set_position(WindowPosition::Physical(PhysicalPosition::new(x, y)));
        }

        let state = Rc::new(RefCell::new(UiRuntimeState::new(local_offset)));
        window.set_history_rows(state.borrow().history_model.clone().into());
        window.set_reply_options(state.borrow().reply_model.clone().into());
        apply_reply(&window, &state.borrow().reply_model, &ReplyState::Idle);

        // Wire reply button -> UiCommand::RequestReply.
        {
            let on_command = self.on_command.clone();
            window.on_request_reply(move || {
                emit_command(&on_command, UiCommand::RequestReply);
            });
        }

        // Capture final geometry on close request before the OS hides/destroys the window.
        let captured_exit_state: Rc<RefCell<Option<WindowState>>> = Rc::new(RefCell::new(None));
        {
            let weak = window.as_weak();
            let fallback_state = restored.clone();
            let captured = captured_exit_state.clone();
            window.window().on_close_requested(move || {
                if let Some(win) = weak.upgrade() {
                    let snapshot = snapshot_window_state(&win, &fallback_state);
                    *captured.borrow_mut() = Some(snapshot);
                }
                CloseRequestResponse::HideWindow
            });
        }

        // Wire UI-thread callbacks directly on this window instance (no global/thread-local state).
        {
            let weak = window.as_weak();
            let bridge = self.bridge.clone();
            let state = state.clone();
            window.on_drain_updates(move || {
                if let Some(win) = weak.upgrade() {
                    let updates = bridge.drain();
                    if !updates.is_empty() {
                        let mut st = state.borrow_mut();
                        apply_updates(&win, &mut st, updates);
                    }
                }
            });
        }

        {
            let weak = window.as_weak();
            let state = state.clone();
            window.on_mark_hotkey_failed(move || {
                if let Some(win) = weak.upgrade() {
                    let mut st = state.borrow_mut();
                    st.hotkey_failed = true;
                    win_refresh_status(&win, &st);
                }
            });
        }

        // Attach cross-thread bridge wakeup to drain queued updates on the Slint event loop.
        {
            let weak = window.as_weak();
            self.bridge.attach_wake(Box::new(move || {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        win.invoke_drain_updates();
                    }
                });
            }));
        }

        // Start dedicated global hotkey thread (T3.6).
        let hotkey_stop = StopToken::new();
        let hotkey_handle = if self.options.enable_hotkey {
            let on_command = self.on_command.clone();
            let weak_for_fail = window.as_weak();
            let handle = HotkeyHandle::start(
                self.options.hotkey.clone(),
                hotkey_stop,
                Box::new(move || {
                    emit_command(&on_command, UiCommand::RequestReply);
                }),
                Box::new(move || {
                    let w = weak_for_fail.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(win) = w.upgrade() {
                            win.invoke_mark_hotkey_failed();
                        }
                    });
                }),
            );
            if !handle.is_registered() {
                window.invoke_mark_hotkey_failed();
            }
            Some(handle)
        } else {
            None
        };

        // Drain any updates that arrived before `show()`.
        window.invoke_drain_updates();

        window.show()?;

        // Run the Slint event loop until the window is closed or `quit_event_loop` is invoked.
        let run_result = slint::run_event_loop();

        // Capture final geometry if closed programmatically (without `on_close_requested`).
        let final_state = captured_exit_state
            .borrow_mut()
            .take()
            .unwrap_or_else(|| snapshot_window_state(&window, &restored));

        // Clean up bridge and hotkey thread (< 500ms).
        self.bridge.detach_wake();

        if let Some(handle) = hotkey_handle {
            handle.stop_and_join();
        }

        let _ = window.hide();

        // Persist window placement once on shutdown (never during event loop).
        if let Some(path) = self.options.window_state_path.as_deref() {
            save_window_state(path, &final_state);
        }

        emit_command(&self.on_command, UiCommand::Quit);

        run_result.map_err(UiError::from)
    }
}

struct UiRuntimeState {
    local_offset: UtcOffset,
    history_index: HistoryIndex,
    history_model: Rc<VecModel<HistoryRow>>,
    reply_model: Rc<VecModel<ReplyOption>>,
    last_stats: StatsSnapshot,
    hotkey_failed: bool,
}

impl UiRuntimeState {
    fn new(local_offset: UtcOffset) -> Self {
        Self {
            local_offset,
            history_index: HistoryIndex::new(),
            history_model: Rc::new(VecModel::default()),
            reply_model: Rc::new(VecModel::default()),
            last_stats: StatsSnapshot {
                partial_translation_on: true,
                ..StatsSnapshot::default()
            },
            hotkey_failed: false,
        }
    }
}

fn emit_command(sink: &Arc<Mutex<UiCommandSink>>, cmd: UiCommand) {
    if let Ok(guard) = sink.lock() {
        (guard)(cmd);
    } else {
        log::error!("UiCommandSink mutex poisoned; dropping command {cmd:?}");
    }
}

fn win_refresh_status(window: &MainWindow, state: &UiRuntimeState) {
    window.set_cost_text(SharedString::from(format_cost_line(&state.last_stats)));
    window.set_status_text(SharedString::from(format_status_line(
        &state.last_stats,
        state.hotkey_failed,
    )));
}

fn to_slint_row(entry: &LogEntry, offset: UtcOffset) -> HistoryRow {
    let formatted = format_entry(entry, offset);
    HistoryRow {
        timestamp: SharedString::from(formatted.timestamp),
        source: SharedString::from(formatted.source),
        translation: SharedString::from(formatted.translation),
        state_kind: formatted.state_kind as i32,
    }
}

fn apply_updates(window: &MainWindow, state: &mut UiRuntimeState, updates: Vec<UiUpdate>) {
    let mut should_scroll_bottom = false;

    for update in updates {
        match update {
            UiUpdate::HistoryLoaded(entries) => {
                let start = state.history_index.load(&entries);
                let mut rows = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut seen: std::collections::HashMap<rtt_core::SentenceId, usize> =
                    std::collections::HashMap::new();
                for entry in &entries[start..] {
                    let row = to_slint_row(entry, state.local_offset);
                    if let Some(&pos) = seen.get(&entry.id) {
                        rows[pos] = row;
                    } else {
                        seen.insert(entry.id, rows.len());
                        rows.push(row);
                    }
                }
                state.history_model.set_vec(rows);
                should_scroll_bottom = true;
            }
            UiUpdate::EntryUpsert(entry) => {
                let follow = window.get_at_bottom();
                let row = to_slint_row(&entry, state.local_offset);
                match state.history_index.upsert(entry.id) {
                    UpsertAction::Replaced { index } => {
                        if index < state.history_model.row_count() {
                            state.history_model.set_row_data(index, row);
                            // If the last row grew in height while pinned to bottom, keep bottom visible.
                            if follow && index + 1 == state.history_model.row_count() {
                                should_scroll_bottom = true;
                            }
                        }
                    }
                    UpsertAction::Appended { evicted } => {
                        if evicted > 0 {
                            let existing_count = state.history_model.row_count();
                            let drop_n = evicted.min(existing_count);
                            let mut kept =
                                Vec::with_capacity(existing_count.saturating_sub(drop_n) + 1);
                            for idx in drop_n..existing_count {
                                if let Some(item) = state.history_model.row_data(idx) {
                                    kept.push(item);
                                }
                            }
                            kept.push(row);
                            state.history_model.set_vec(kept);
                        } else {
                            state.history_model.push(row);
                        }
                        if follow {
                            should_scroll_bottom = true;
                        }
                    }
                }
            }
            UiUpdate::Reply(reply_state) => {
                apply_reply(window, &state.reply_model, &reply_state);
            }
            UiUpdate::Stats(stats) => {
                state.last_stats = stats;
                win_refresh_status(window, state);
            }
            UiUpdate::Source(status) => {
                let (banner, is_error) = format_source_banner(&status);
                window.set_source_banner(SharedString::from(banner));
                window.set_source_banner_error(is_error);
            }
            UiUpdate::Notice(text) => {
                window.set_notice_text(SharedString::from(text));
            }
        }
    }

    if should_scroll_bottom {
        window.invoke_scroll_to_bottom();
        let weak = window.as_weak();
        Timer::single_shot(Duration::from_millis(16), move || {
            if let Some(win) = weak.upgrade() {
                if win.get_at_bottom() {
                    win.invoke_scroll_to_bottom();
                }
            }
        });
    }
}

fn apply_reply(window: &MainWindow, reply_model: &Rc<VecModel<ReplyOption>>, state: &ReplyState) {
    match format_reply_state(state) {
        FormattedReply::Plain {
            text,
            is_error,
            is_muted,
        } => {
            window.set_reply_mode(0);
            window.set_reply_plain_text(SharedString::from(text));
            window.set_reply_plain_is_error(is_error);
            window.set_reply_plain_is_muted(is_muted);
        }
        FormattedReply::Structured {
            target_en,
            target_ko,
            replies,
        } => {
            window.set_reply_mode(1);
            window.set_target_en(SharedString::from(target_en));
            window.set_target_ko(SharedString::from(target_ko));
            let items: Vec<ReplyOption> = replies
                .into_iter()
                .map(|(en, ko)| ReplyOption {
                    en: SharedString::from(en),
                    ko: SharedString::from(ko),
                })
                .collect();
            reply_model.set_vec(items);
        }
    }
}

fn snapshot_window_state(window: &MainWindow, fallback: &WindowState) -> WindowState {
    if window.window().is_minimized() {
        let mut preserved = fallback.clone();
        preserved.split_ratio = window.get_split_ratio();
        return preserved.sanitized();
    }

    let pos = window.window().position();
    let phys_size = window.window().size();
    let scale = window.window().scale_factor();
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let logical_w = phys_size.width as f32 / safe_scale;
    let logical_h = phys_size.height as f32 / safe_scale;

    let candidate = WindowState {
        x: Some(pos.x),
        y: Some(pos.y),
        width: logical_w,
        height: logical_h,
        split_ratio: window.get_split_ratio(),
    };

    let monitors = enumerate_monitor_work_areas();
    let validated = candidate.validated_for_monitors(safe_scale, &monitors);
    if validated.x.is_none() {
        WindowState {
            x: fallback.x,
            y: fallback.y,
            ..validated
        }
        .sanitized()
    } else {
        validated
    }
}

/// Requests that the active Slint event loop exit cleanly.
///
/// Safe to call from any thread (intended for tests, demos, and controlled shutdown).
pub fn request_quit() {
    let _ = slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    });
}
