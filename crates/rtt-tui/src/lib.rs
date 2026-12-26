#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Terminal UI (`rtt`) for RTT built with `ratatui`.
//!
//! Connects engine assembly (`rtt-runtime`) with formatting, history,
//! global hotkey, and clipboard helpers (`rtt-uicommon`).

pub(crate) mod chrome;
pub mod cli;
pub mod current_renderer;
pub mod dictate;
pub mod dictate_edit;
pub(crate) mod dictate_tui;
pub mod explorer;
#[cfg(any(test, feature = "testing"))]
pub mod fake_backend;
pub mod hit;
pub mod key_config;
pub(crate) mod keymap;
pub mod layout;
pub(crate) mod markdown;
#[cfg(test)]
mod markdown_golden_tests;
#[cfg(test)]
mod notes_golden_tests;
pub(crate) mod notes_layout;
pub mod onboarding;
pub mod runner;
pub(crate) mod screens;
pub mod selection;
pub mod state;
pub mod terminal;
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub mod test_support;
pub mod theme;
pub mod timeline;
pub mod wrap;

pub use chrome::{
    render_tui, MIN_FRAMED_HEIGHT, MIN_FRAMED_WIDTH, MIN_HEIGHT_FOR_FOOTER_SPACER,
    SCROLLBAR_THUMB_SYMBOL,
};
pub use cli::{
    dictate_help_text, parse_cli_args, usage_help_text, CliArgs, DictateCliArgs, DictateMode,
    UsageCliArgs,
};
pub use current_renderer::{BoldCurrentRenderer, CurrentSentenceInput, CurrentSentenceRenderer};
pub use dictate::run_dictate_cli;
pub use explorer::{
    enumerate_drives, AudioFileExplorer, ExplorerAction, DEFAULT_SUPPORTED_EXTENSIONS,
};
#[cfg(any(test, feature = "testing"))]
pub use fake_backend::{
    FakeConsentSession, FakeFirstRunCaptions, FakeSessionBackend, FakeSettingsBackend,
    FAKE_TICK_STEP_MS,
};
pub use hit::{
    HitMap, HitTarget, MouseInput, MouseTracker, ScrollTarget, DOUBLE_CLICK_MS, WHEEL_STEP,
};
pub use key_config::{
    format_keys_for_data_dir, format_keys_report, korean_jamo_for_ascii_letter, KeymapLoadResult,
    RebindableAction, RuntimeKeymap,
};
pub use layout::{
    drag_splitter_pct, live_layout, notes_split, notes_split_with_header, LiveLayout,
    LiveLayoutFlags, NotesSplit, OptionalPaneSizes, PaneSizes, Splitter, DEFAULT_NOTES_HEIGHT_PCT,
    DEFAULT_NOTES_MAX_HEIGHT, DEFAULT_NOTES_MIN_HEIGHT, DEFAULT_NOTES_MIN_WIDTH,
    DEFAULT_NOTES_WIDTH_PCT, DEFAULT_SAY_HEIGHT_PCT, DEFAULT_SUMMARY_HEIGHT_PCT,
    DEFAULT_SUMMARY_WIDTH_PCT, MIN_KEYNOTES_SUB_HEIGHT, MIN_NOTES_HEIGHT, MIN_NOTES_SUB_HEIGHT,
    MIN_NOTES_SUB_WIDTH, MIN_NOTES_WIDTH, MIN_SAY_HEIGHT, MIN_TRANSLATION_HEIGHT,
    MIN_TRANSLATION_WIDTH, NOTES_WIDE_HEADER_LINES, PANE_PCT_MAX, PANE_PCT_MIN,
    WIDE_LAYOUT_MIN_WIDTH,
};
pub use onboarding::{
    format_consent_elapsed, render_onboarding, render_onboarding_in_buffer, ConsentSession,
    FirstRunCaptions, FirstRunOutcome, OnboardingAction, OnboardingState, OnboardingStep,
    SystemFirstRunCaptions, CONSENT_POLL_INTERVAL, MISSING_LIVE_CAPTIONS_NOTICE,
};
pub use runner::{
    persist_layout_config, persist_notes_pane_config, prepare_tui_session,
    prepare_tui_session_with_deps, prepare_tui_session_with_overrides, run_tui_app,
    run_tui_loop_with_backend, run_tui_loop_with_backends, ActivityMeterFactory,
    NoopSessionBackend, NoopSettingsBackend, PreparedTuiSession, SessionTickScheduler, TuiError,
    TuiLaunchConfig, TuiOptions, TuiSessionDeps, TuiSessionOverrides, TuiSink,
    SESSION_TICK_INTERVAL,
};
pub use screens::live::coach_panel::CoachPickerState;
pub use screens::live::memo_input::{
    normalize_pin_text, MAX_MEMO_INPUT_CHARS, MAX_PIN_KEYNOTE_CHARS, NOTE_DELETE_CONFIRM_TEXT,
    PIN_EMPTY_NOTICE,
};
pub use screens::live::save::{format_save_outcome, SaveOption, SavePanelState, SAVE_EMPTY_TEXT};
pub use screens::live::say::{
    resolve_say_languages, SayEntry, MAX_SAY_ENTRIES, MAX_SAY_INPUT_CHARS, SAY_TRANSLATING_TEXT,
};
pub use screens::live::{
    HISTORY_EARLIER_DIVIDER, HISTORY_LOADING_TEXT, HISTORY_START_TEXT, OLDER_HISTORY_PAGE_LIMIT,
};
pub use screens::range_summary::{
    compute_range_summary_popup_rect, format_range_summary_header, RANGE_SUMMARY_EMPTY_NOTICE,
};
pub use screens::settings::{
    compute_dropdown_rect, compute_settings_popup_rect, format_model_price, format_probe_seconds,
    format_review_setting_value, render_dropdown, render_key_input_rows, DestinationPickerAction,
    DestinationPickerState, DropdownHeader, DropdownItem, DropdownPlacement, DropdownView,
    KeyInputAction, KeyInputFocus, KeyInputState, ModelPickerAction, ModelPickerState,
    ModelPickerUpdateResult, ReviewDbPickerAction, ReviewDbPickerState, ReviewMenuAction,
    ReviewMenuItem, ReviewMenuState, SettingsDropdownAction, SettingsDropdownKind,
    SettingsDropdownState, SettingsRow, SettingsSubView, SettingsTabState, ALL_PROVIDERS,
    DROPDOWN_MAX_VISIBLE_ROWS, KEY_REMOVE_CONFIRM_TEXT, NON_ASCII_KEY_HINT, REVIEW_CHECK_NOW_LABEL,
    REVIEW_DB_INVALID_REASON, SAME_AS_TRANSLATION_LABEL,
};
pub use selection::{
    annotate_wrapped_lines, extract_selected_text, selected_cell_range_for_line,
    selection_time_range, PaneViewport, SelectableLine, SelectableLines, SelectablePane, Selection,
    SELECTION_COPY_FEEDBACK_DURATION,
};
pub use state::{
    format_duration_compact, format_elapsed_hms, format_level_meter, format_note_hm,
    format_review_state, format_session_datetime, ActiveTab, AlertLine, DisplayMode, LangPanelRow,
    LangPanelState, LiveFocus, RecordingBadge, TuiAction, TuiState, COPIED_LABEL,
    COPY_FEEDBACK_DURATION, NOTES_EMPTY_DISABLED_TEXT, NOTES_EMPTY_ENABLED_TEXT,
    NOTES_EXPORT_LOCAL_TEXT, NOTES_EXPORT_PENDING_TEXT, NOTES_UPDATING_TEXT,
    NOTES_WRITING_SUMMARY_TEXT, NO_API_KEY_STATUS_TEXT, PLAYER_SEEK_BIG_STEP_MS,
    PLAYER_SEEK_STEP_MS, REVIEW_DRAFTING_TEXT, REVIEW_EMPTY_TEXT, REVIEW_LOCAL_TEXT,
    REVIEW_REJECTED_TEXT, SPINNER_TICK_INTERVAL, TRASH_CONFIRM_DURATION,
};
pub use terminal::{
    dispatch_panic_hook, install_panic_restore_hook, is_stdout_terminal, CrosstermOps,
    LiveTerminal, PanicHookAction, TerminalGuard, TerminalOps, TERMINAL_TITLE,
};
pub use theme::{
    detect_terminal_theme, is_no_color_env_set, parse_theme_from_args, resolve_theme,
    resolve_theme_with, Theme, ThemeChoice, ThemeResolution, AUTO_DETECT_TIMEOUT,
};
pub use timeline::{
    fill_timeline_markers, format_timeline_annotation, format_timeline_range,
    format_timeline_start, MarkerKind, TimelineAnnotation, TimelineScale, TimelineSegment,
    GAP_THRESHOLD_MS, TIMELINE_MARKER_AUTO_SYMBOL, TIMELINE_MARKER_PINNED_SYMBOL,
    TIMELINE_POPOVER_MAX_ITEMS,
};
pub use wrap::{
    dialogue_item_width, display_width, middle_truncate_path, right_align_offset,
    truncate_to_width, wrap_right_aligned, wrap_text, AlignedLine, DIALOGUE_MIN_ITEM_WIDTH,
    DIALOGUE_NARROW_THRESHOLD,
};
