#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Terminal UI (`rtt`) for RTT built with `ratatui`.
//!
//! Connects engine assembly (`rtt-runtime`) with formatting, history,
//! global hotkey, and clipboard helpers (`rtt-uicommon`).

pub mod cli;
pub mod current_renderer;
pub mod explorer;
pub mod fake_backend;
pub mod render;
pub mod runner;
pub mod state;
pub mod terminal;
pub mod theme;
pub mod wrap;

pub use cli::{parse_cli_args, CliArgs};
pub use current_renderer::{BoldCurrentRenderer, CurrentSentenceInput, CurrentSentenceRenderer};
pub use explorer::{
    enumerate_drives, AudioFileExplorer, ExplorerAction, DEFAULT_SUPPORTED_EXTENSIONS,
};
pub use fake_backend::{FakeSessionBackend, FAKE_TICK_STEP_MS};
pub use render::{
    render_tui, MIN_FRAMED_HEIGHT, MIN_FRAMED_WIDTH, MIN_HEIGHT_FOR_FOOTER_SPACER,
    SCROLLBAR_THUMB_SYMBOL,
};
pub use runner::{
    prepare_tui_session, prepare_tui_session_with_deps, prepare_tui_session_with_overrides,
    run_tui_app, run_tui_loop, run_tui_loop_with_backend, run_tui_loop_with_backends,
    ActivityMeterFactory, NoopSessionBackend, NoopSettingsBackend, PreparedTuiSession,
    SessionTickScheduler, TuiError, TuiLaunchConfig, TuiOptions, TuiSessionDeps,
    TuiSessionOverrides, TuiSink, SESSION_TICK_INTERVAL,
};
pub use state::{
    format_duration_compact, format_elapsed_hms, format_level_meter, format_session_datetime,
    ActiveTab, AlertLine, DisplayMode, LangPanelRow, LangPanelState, RecordingBadge, TuiAction,
    TuiState, COPIED_LABEL, COPY_FEEDBACK_DURATION, PLAYER_SEEK_BIG_STEP_MS, PLAYER_SEEK_STEP_MS,
    SPINNER_TICK_INTERVAL, TRASH_CONFIRM_DURATION,
};
pub use terminal::{
    dispatch_panic_hook, install_panic_restore_hook, is_stdout_terminal, CrosstermOps,
    LiveTerminal, PanicHookAction, TerminalGuard, TerminalOps, TERMINAL_TITLE,
};
pub use theme::{
    detect_terminal_theme, is_no_color_env_set, parse_theme_from_args, resolve_theme,
    resolve_theme_with, Theme, ThemeChoice, ThemeResolution, AUTO_DETECT_TIMEOUT,
};
pub use wrap::{
    dialogue_item_width, display_width, middle_truncate_path, right_align_offset,
    truncate_to_width, wrap_right_aligned, wrap_text, AlignedLine, DIALOGUE_MIN_ITEM_WIDTH,
    DIALOGUE_NARROW_THRESHOLD,
};
