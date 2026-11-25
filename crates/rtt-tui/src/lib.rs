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
pub mod theme;
pub mod wrap;

pub use current_renderer::{BoldCurrentRenderer, CurrentSentenceInput, CurrentSentenceRenderer};
pub use render::{
    render_tui, MIN_FRAMED_HEIGHT, MIN_FRAMED_WIDTH, MIN_HEIGHT_FOR_FOOTER_SPACER,
    SCROLLBAR_THUMB_SYMBOL,
};
pub use runner::{run_tui_app, run_tui_loop, TuiError, TuiOptions, TuiSink};
pub use state::{
    format_elapsed_hms, format_level_meter, ActiveTab, AlertLine, DisplayMode, RecordingBadge,
    TuiAction, TuiState, COPIED_LABEL, COPY_FEEDBACK_DURATION, SPINNER_TICK_INTERVAL,
};
pub use terminal::{
    dispatch_panic_hook, install_panic_restore_hook, is_stdout_terminal, CrosstermOps,
    LiveTerminal, PanicHookAction, TerminalGuard, TerminalOps, TERMINAL_TITLE,
};
pub use theme::{
    detect_terminal_theme, is_no_color_env_set, parse_theme_from_args, resolve_theme,
    resolve_theme_with, Theme, ThemeChoice, ThemeResolution, AUTO_DETECT_TIMEOUT,
};
pub use wrap::{display_width, truncate_to_width, wrap_text};
