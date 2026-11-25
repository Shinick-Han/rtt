#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Terminal UI (`rtt-tui`) for RTT built with `ratatui`.
//!
//! Shares engine assembly (`rtt-runtime`) and UI-toolkit-independent formatting, history,
//! global hotkey, and clipboard helpers (`rtt-uicommon`) with the desktop Slint version.

pub mod current_renderer;
pub mod render;
pub mod runner;
pub mod state;
pub mod terminal;
pub mod wrap;

pub use current_renderer::{BoldCurrentRenderer, CurrentSentenceInput, CurrentSentenceRenderer};
pub use render::render_tui;
pub use runner::{run_tui_app, run_tui_loop, TuiError, TuiOptions, TuiSink};
pub use state::{
    AlertLine, TuiAction, TuiState, COPIED_LABEL, COPY_FEEDBACK_DURATION, SPINNER_TICK_INTERVAL,
};
pub use terminal::{
    dispatch_panic_hook, install_panic_restore_hook, is_stdout_terminal, CrosstermOps,
    LiveTerminal, PanicHookAction, TerminalGuard, TerminalOps, TERMINAL_TITLE,
};
pub use wrap::{display_width, truncate_to_width, wrap_text};
