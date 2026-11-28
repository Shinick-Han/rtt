//! Pure TUI state machine handling `UiUpdate`, `SessionUpdate`, keyboard events, follow/scroll,
//! explorer modal, inline rename, delete confirmation, and timers
//! (docs/tui-plan.md 3.1, 3.3, 3.5; docs/session-plan.md U-1..U-9).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use rtt_core::{
    CaptionLocale, Config, EntryState, ExportState, Lang, ModelPurpose, NotesExport, NotesView,
    Provider, ReplyState, ReviewState, ReviewStatus, SentenceId, StatsSnapshot, SummaryState,
    Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, Level, MicCaptionsState, MicMode, PlayerStatus,
    RecordingStatus, SessionCommand, SessionId, SessionSummary, SessionUpdate, SettingsCommand,
    SettingsStatus, SettingsTask, SettingsUpdate, TranscriptLine, WorkMode,
};
use rtt_uicommon::format::{
    format_cost_line, format_entry, format_reply_state, format_source_banner, format_status_line,
    FormattedReply, FormattedRow,
};
use rtt_uicommon::history::{HistoryIndex, UpsertAction};
use throbber_widgets_tui::ThrobberState;
use time::{OffsetDateTime, UtcOffset};

use crate::explorer::{AudioFileExplorer, ExplorerAction, DEFAULT_SUPPORTED_EXTENSIONS};
use crate::hit::{HitMap, HitTarget, MouseInput, MouseTracker};
use crate::settings_ui::{
    DestinationPickerAction, DestinationPickerState, KeyInputAction, KeyInputState,
    ModelPickerAction, ModelPickerState, ModelPickerUpdateResult, ReviewDbPickerAction,
    ReviewDbPickerState, ReviewMenuAction, ReviewMenuState, SettingsRow, SettingsSubView,
    SettingsTabState,
};
use crate::theme::Theme;

/// Duration for which `"Copied"` remains visible after copying a reply (docs/tui-plan.md 3.5).
pub const COPY_FEEDBACK_DURATION: Duration = Duration::from_secs(1);

/// Animation tick interval for the reply-generating spinner (R2-1).
pub const SPINNER_TICK_INTERVAL: Duration = Duration::from_millis(100);

/// Timeout window for confirming a two-step session trash (`Delete` twice, U-6).
pub const TRASH_CONFIRM_DURATION: Duration = Duration::from_secs(3);

/// Display label shown at the end of a copied reply line.
pub const COPIED_LABEL: &str = "Copied";

/// Muted status bar indicator shown when no API key is configured (`onboard-plan` U-5).
pub const NO_API_KEY_STATUS_TEXT: &str = "No key";

/// Seek step for plain `←` / `→` in the Player screen (5 seconds, U-6).
pub const PLAYER_SEEK_STEP_MS: i64 = 5_000;

/// Seek step for `Shift+←` / `Shift+→` in the Player screen (30 seconds, U-6).
pub const PLAYER_SEEK_BIG_STEP_MS: i64 = 30_000;

/// Empty Notes tab copy when automatic live notes are enabled (`notes-plan` N-C1).
pub const NOTES_EMPTY_ENABLED_TEXT: &str =
    "Key points appear here a few minutes into a conversation.";

/// Empty Notes tab copy when automatic live notes are disabled (`notes-plan` N-C2).
pub const NOTES_EMPTY_DISABLED_TEXT: &str = "Live notes are off. Press F8 for a summary.";

/// Notes header export badge when export is off (`notes-plan` N-C7).
pub const NOTES_EXPORT_LOCAL_TEXT: &str = "Saved locally";

/// Notes header export badge when remote export is pending retry (`notes-plan` N-C7).
pub const NOTES_EXPORT_PENDING_TEXT: &str = "Export pending";

/// Notes summary streaming label (`notes-plan` N-C8).
pub const NOTES_WRITING_SUMMARY_TEXT: &str = "Writing summary…";

/// Notes keynote refresh label (`notes-plan` N-C8).
pub const NOTES_UPDATING_TEXT: &str = "Updating…";

/// Brief generation in-progress label (`review-plan` RV-1).
pub const REVIEW_DRAFTING_TEXT: &str = "Writing brief…";

/// Empty brief label when no decisions or action items were found (`review-plan` RV-2).
pub const REVIEW_EMPTY_TEXT: &str = "No decisions or action items";

/// Rejected brief label (`review-plan` RV-5).
pub const REVIEW_REJECTED_TEXT: &str = "Brief rejected";

/// Local-only brief saved label when export is off (`review-plan` RV-7).
pub const REVIEW_LOCAL_TEXT: &str = "Brief saved locally";

/// Formats a non-idle [`ReviewState`] into its fixed UI string (`review-plan` 4.6 RV-1..RV-7)
/// and whether it should be styled as an error (`danger`).
#[must_use]
pub fn format_review_state(state: &ReviewState) -> Option<(String, bool)> {
    match state {
        ReviewState::Idle => None,
        ReviewState::Drafting => Some((REVIEW_DRAFTING_TEXT.to_string(), false)),
        ReviewState::Empty => Some((REVIEW_EMPTY_TEXT.to_string(), false)),
        ReviewState::Local => Some((REVIEW_LOCAL_TEXT.to_string(), false)),
        ReviewState::Proposed { target } => {
            Some((format!("Brief sent for review · {target}"), false))
        }
        ReviewState::Merged { target } => Some((format!("Brief merged into {target}"), false)),
        ReviewState::Rejected => Some((REVIEW_REJECTED_TEXT.to_string(), false)),
        ReviewState::Failed { message } => Some((format!("Brief failed: {message}"), true)),
    }
}

/// Top-level tab shown in the top border of the framed TUI (`session-plan` U-1/U-2,
/// `onboard-plan` U-4, `liveui-plan` L-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    /// Real-time caption, translation, reply, and live notes screen.
    #[default]
    Live,
    /// Saved sessions list screen.
    Sessions,
    /// Audio/transcript player screen (visible only while a player session is open).
    Player,
    /// API provider/key/model, language, and notes settings screen (`onboard-plan` U-4, N-U5).
    Settings,
}

impl ActiveTab {
    /// English tab label rendered inside the top frame border.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Sessions => "Sessions",
            Self::Player => "Playback",
            Self::Settings => "Settings",
        }
    }
}

/// Displayed work mode label shown on the right of the outer status bar (session-plan.md U-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// Captions + translation (`"Translate"`).
    #[default]
    Translate,
    /// Captions only (`"Transcribe"`).
    Transcribe,
    /// Audio recording only (`"Record only"`).
    RecordOnly,
}

impl DisplayMode {
    /// English mode label shown on the status bar.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Translate => "Translate",
            Self::Transcribe => "Transcribe",
            Self::RecordOnly => "Record only",
        }
    }
}

impl From<WorkMode> for DisplayMode {
    fn from(mode: WorkMode) -> Self {
        match mode {
            WorkMode::Translate => Self::Translate,
            WorkMode::Transcribe => Self::Transcribe,
            WorkMode::RecordOnly => Self::RecordOnly,
        }
    }
}

/// Active recording indicator displayed on the left of the outer status bar (U-3, MU-3).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingBadge {
    /// Session display name (e.g. `"Meeting-1125"`).
    pub name: String,
    /// Elapsed recording time in milliseconds (`HH:MM:SS`).
    pub elapsed_ms: u64,
    /// Three normalized system audio level samples in `0.0..=1.0`, rendered as 3 block bars.
    pub level_bars: [f32; 3],
    /// Optional three normalized microphone level samples when recording a mic track (MU-3).
    pub mic_level_bars: Option<[f32; 3]>,
}

const LEVEL_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

fn normalize_level(level: Level) -> f32 {
    let x = if level.rms.is_finite() && level.rms > 0.0 {
        level.rms
    } else if level.peak.is_finite() && level.peak > 0.0 {
        level.peak
    } else {
        0.0
    };
    if x <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * x.log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// Formats elapsed milliseconds as `HH:MM:SS` for the status bar recording clock.
#[must_use]
pub fn format_elapsed_hms(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1_000;
    let hours = total_secs / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// Formats a duration in milliseconds as `MM:SS` under one hour, or `HH:MM:SS` at or above one hour
/// (docs/session-plan.md U-7, U-8).
#[must_use]
pub fn format_duration_compact(duration_ms: u64) -> String {
    let total_secs = duration_ms / 1_000;
    let hours = total_secs / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Formats a UTC [`Timestamp`] into local `MM-DD HH:MM` for the Sessions list (U-7).
#[must_use]
pub fn format_session_datetime(ts: Timestamp, offset: UtcOffset) -> String {
    let nanos = i128::from(ts.as_millis()) * 1_000_000;
    match OffsetDateTime::from_unix_timestamp_nanos(nanos) {
        Ok(dt) => {
            let local = dt.to_offset(offset);
            format!(
                "{:02}-{:02} {:02}:{:02}",
                u8::from(local.month()),
                local.day(),
                local.hour(),
                local.minute()
            )
        }
        Err(_) => "--/-- --:--".to_string(),
    }
}

/// Formats a UTC [`Timestamp`] into local `HH:MM` for keynotes and summary headers (`notes-plan` N-U2).
#[must_use]
pub fn format_note_hm(ts: Timestamp, offset: UtcOffset) -> String {
    let nanos = i128::from(ts.as_millis()) * 1_000_000;
    match OffsetDateTime::from_unix_timestamp_nanos(nanos) {
        Ok(dt) => {
            let local = dt.to_offset(offset);
            format!("{:02}:{:02}", local.hour(), local.minute())
        }
        Err(_) => "--:--".to_string(),
    }
}

/// Renders 3 linear level values (`0.0..=1.0`) as a 3-cell Unicode block meter (`▁`..`█`).
#[must_use]
pub fn format_level_meter(bars: [f32; 3]) -> String {
    let mut out = String::with_capacity(9);
    for val in bars {
        let clamped = if val.is_finite() {
            val.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let idx = ((clamped * 7.0).round() as usize).min(LEVEL_BLOCKS.len() - 1);
        out.push(LEVEL_BLOCKS[idx]);
    }
    out
}

/// Resolved alert/info line shown directly above the bottom bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertLine {
    /// Text content to render.
    pub text: String,
    /// `true` when this alert represents an error (rendered in ANSI red / `danger`).
    pub is_error: bool,
    /// `true` when this alert contains unparsed raw reply text (allowed to wrap up to 3 lines).
    pub is_raw: bool,
}

/// Focused pane inside the Live tab (`liveui-plan` L-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LiveFocus {
    /// Translation and caption history pane.
    #[default]
    Translation,
    /// Embedded live notes and summary pane.
    Notes,
}

/// Focused row in the F10 language selection panel (`lang-plan` U-L1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangPanelRow {
    /// Listening / Live Captions recognition locale (`CaptionLocale`, cycles `installed`).
    Caption,
    /// Translation and reply-gloss language (`Lang`, cycles `Lang::ALL`).
    Target,
}

/// Open state of the F10 language selection panel (`lang-plan` U-L1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LangPanelState {
    /// Currently focused row.
    pub selected_row: LangPanelRow,
    /// Currently highlighted recognition locale (`None` if `installed` is empty).
    pub selected_caption: Option<CaptionLocale>,
    /// Recognition locale when the panel opened (used to send only changed commands on Enter).
    pub original_caption: Option<CaptionLocale>,
    /// Currently highlighted translation and reply-gloss language.
    pub selected_target: Lang,
    /// Target language when the panel opened (used to send only changed commands on Enter).
    pub original_target: Lang,
}

/// Side effect produced by [`TuiState::handle_key`] for the outer runner to execute.
#[derive(Debug, Clone, PartialEq)]
pub enum TuiAction {
    /// No external action needed.
    None,
    /// Send a [`UiCommand`] to the runtime pipeline.
    Command(UiCommand),
    /// Copy the selected reply's text (`ReplyPair::text`) to the system clipboard.
    CopyToClipboard(String),
    /// Dispatch a [`SessionCommand`] to the single-threaded [`rtt_session_core::SessionBackend`].
    Session(SessionCommand),
    /// Dispatch multiple [`SessionCommand`]s in order (e.g. F10 panel applying both caption and target).
    Sessions(Vec<SessionCommand>),
    /// Dispatch a [`UiCommand`] first and then a [`SessionCommand`] (used by F4, L-3).
    CommandAndSession(UiCommand, SessionCommand),
    /// Dispatch a [`SettingsCommand`] to [`rtt_session_core::SettingsBackend`] (`onboard-plan` U-4).
    Settings(SettingsCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenameInput {
    id: SessionId,
    buffer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingTrash {
    id: SessionId,
    expires_at: Instant,
}

/// In-memory view state for the RTT terminal UI.
#[derive(Debug)]
pub struct TuiState {
    local_offset: UtcOffset,
    theme: Theme,
    active_tab: ActiveTab,
    player_open: bool,
    display_mode: DisplayMode,
    mic_mode: MicMode,
    mic_captions_state: MicCaptionsState,
    language_status: LanguageStatus,
    lang_panel: Option<LangPanelState>,
    lang_alert_active: bool,
    recording_badge: Option<RecordingBadge>,
    recording_session_id: Option<SessionId>,
    level_history: [f32; 3],
    mic_level_history: [f32; 3],
    history_index: HistoryIndex,
    rows: Vec<FormattedRow>,
    row_meta: Vec<(SentenceId, EntryState)>,
    max_seen_id: Option<SentenceId>,
    live_floor: SentenceId,

    source_banner: String,
    source_banner_error: bool,
    notice_text: String,
    last_stats: StatsSnapshot,
    hotkey_failed: bool,

    reply_open: bool,
    reply_generating: bool,
    reply_options: Vec<(String, Option<String>)>,
    reply_plain_text: String,
    reply_plain_is_error: bool,
    reply_plain_is_raw: bool,

    copied_index: Option<usize>,
    copied_until: Option<Instant>,
    throbber_state: ThrobberState,
    next_spinner_tick: Option<Instant>,

    follow: bool,
    scroll_top: usize,
    last_viewport_height: usize,
    last_total_lines: usize,
    pending_evicted_rows: usize,

    // ---- S3b session, explorer, and player state (driven by SessionUpdate)
    sessions_dir_display: String,
    last_open_dir: Option<PathBuf>,
    supported_extensions: Vec<String>,
    sessions: Vec<SessionSummary>,
    session_selected: usize,
    session_scroll_top: usize,
    session_viewport_height: usize,
    rename_input: Option<RenameInput>,
    pending_trash: Option<PendingTrash>,
    explorer: Option<AudioFileExplorer>,

    player_status: PlayerStatus,
    player_transcript: Vec<TranscriptLine>,
    player_follow: bool,
    player_selected: usize,
    player_scroll_top: usize,

    session_alert: Option<AlertLine>,

    // ---- ONBOARD M1 settings tab and status-bar key state (U-4, U-5)
    settings_status: SettingsStatus,
    key_state_known: bool,
    settings_tab: SettingsTabState,
    exe_path_display: String,

    // ---- NOTES M1 live notes and summary view state (N-U2, N-U3)
    notes_view: NotesView,
    notes_export: ExportState,
    last_pipeline_review: ReviewState,
    review_status: ReviewStatus,
    notes_follow: bool,
    notes_scroll_top: usize,
    notes_viewport_height: usize,
    notes_total_lines: usize,

    // ---- LIVEUI M0/M1 mouse hit-testing and Live notes pane state (M-2..M-10, L-2..L-11)
    mouse_enabled: bool,
    notes_pane: bool,
    notes_pane_temp_shown: bool,
    notes_pane_rendered: Option<bool>,
    pending_notes_pane_save: Option<bool>,
    live_focus: LiveFocus,
    lang_panel_value_x: u16,
    hit_map: HitMap,
    mouse_tracker: MouseTracker,
}

impl TuiState {
    /// Creates an empty TUI state with the supplied local UTC offset and [`Theme::Plain`].
    #[must_use]
    pub fn new(local_offset: UtcOffset) -> Self {
        Self::with_theme(local_offset, Theme::Plain)
    }

    /// Creates an empty TUI state with the supplied local UTC offset and resolved [`Theme`].
    #[must_use]
    pub fn with_theme(local_offset: UtcOffset, theme: Theme) -> Self {
        Self {
            local_offset,
            theme,
            active_tab: ActiveTab::Live,
            player_open: false,
            display_mode: DisplayMode::Translate,
            mic_mode: MicMode::Off,
            mic_captions_state: MicCaptionsState::Off,
            language_status: LanguageStatus {
                caption: CaptionLocaleState::Unknown,
                installed: Vec::new(),
                target: Lang::Ko,
            },
            lang_panel: None,
            lang_alert_active: false,
            recording_badge: None,
            recording_session_id: None,
            level_history: [0.0; 3],
            mic_level_history: [0.0; 3],
            history_index: HistoryIndex::new(),
            rows: Vec::new(),
            row_meta: Vec::new(),
            max_seen_id: None,
            live_floor: SentenceId(0),
            source_banner: String::new(),
            source_banner_error: false,
            notice_text: String::new(),
            last_stats: StatsSnapshot {
                partial_translation_on: true,
                ..StatsSnapshot::default()
            },
            hotkey_failed: false,
            reply_open: false,
            reply_generating: false,
            reply_options: Vec::new(),
            reply_plain_text: String::new(),
            reply_plain_is_error: false,
            reply_plain_is_raw: false,
            copied_index: None,
            copied_until: None,
            throbber_state: ThrobberState::default(),
            next_spinner_tick: None,
            follow: true,
            scroll_top: 0,
            last_viewport_height: 0,
            last_total_lines: 0,
            pending_evicted_rows: 0,
            sessions_dir_display: String::new(),
            last_open_dir: None,
            supported_extensions: DEFAULT_SUPPORTED_EXTENSIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            sessions: Vec::new(),
            session_selected: 0,
            session_scroll_top: 0,
            session_viewport_height: 0,
            rename_input: None,
            pending_trash: None,
            explorer: None,
            player_status: PlayerStatus::Closed,
            player_transcript: Vec::new(),
            player_follow: true,
            player_selected: 0,
            player_scroll_top: 0,
            session_alert: None,
            settings_status: {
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
            },
            key_state_known: false,
            settings_tab: SettingsTabState::new(),
            exe_path_display: String::new(),
            notes_view: NotesView::default(),
            notes_export: ExportState::Local,
            last_pipeline_review: ReviewState::Idle,
            review_status: ReviewStatus::default(),
            notes_follow: true,
            notes_scroll_top: 0,
            notes_viewport_height: 0,
            notes_total_lines: 0,
            mouse_enabled: true,
            notes_pane: true,
            notes_pane_temp_shown: false,
            notes_pane_rendered: None,
            pending_notes_pane_save: None,
            live_focus: LiveFocus::Translation,
            lang_panel_value_x: 0,
            hit_map: HitMap::new(),
            mouse_tracker: MouseTracker::new(),
        }
    }

    /// Returns the local UTC offset used for formatting session and caption timestamps.
    #[must_use]
    pub fn local_offset(&self) -> UtcOffset {
        self.local_offset
    }

    /// Returns the active resolved [`Theme`].
    #[must_use]
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Updates the active resolved [`Theme`].
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Returns the display path shown on line 0 of the Sessions screen (U-7).
    #[must_use]
    pub fn sessions_dir_display(&self) -> &str {
        &self.sessions_dir_display
    }

    /// Sets the display path shown on line 0 of the Sessions screen (U-7).
    pub fn set_sessions_dir_display(&mut self, path: impl Into<String>) {
        self.sessions_dir_display = path.into();
    }

    /// Returns the starting directory used when opening the audio file explorer (U-9).
    #[must_use]
    pub fn last_open_dir(&self) -> Option<&Path> {
        self.last_open_dir.as_deref()
    }

    /// Sets the starting directory used when opening the audio file explorer (U-9).
    pub fn set_last_open_dir(&mut self, dir: Option<PathBuf>) {
        self.last_open_dir = dir;
    }

    /// Overrides the allowed audio file extensions shown by the explorer (S4 wires `rtt_audio`).
    pub fn set_supported_extensions(&mut self, extensions: &[&str]) {
        self.supported_extensions = extensions.iter().map(|s| (*s).to_string()).collect();
    }

    /// Returns the currently selected screen tab.
    #[must_use]
    pub fn active_tab(&self) -> ActiveTab {
        self.active_tab
    }

    /// Sets the active screen tab (ignores `ActiveTab::Player` if the player is closed).
    pub fn set_active_tab(&mut self, tab: ActiveTab) {
        if tab == ActiveTab::Player && !self.player_open {
            return;
        }
        self.active_tab = tab;
    }

    /// Returns whether the audio player tab is open and visible in the top border (U-2).
    #[must_use]
    pub fn is_player_open(&self) -> bool {
        self.player_open
    }

    /// Sets whether the audio player is open. Closing while on the Player tab switches to Sessions.
    pub fn set_player_open(&mut self, open: bool) {
        self.player_open = open;
        if !open && self.active_tab == ActiveTab::Player {
            self.active_tab = ActiveTab::Sessions;
        }
    }

    /// Returns the ordered list of currently visible tabs (omitting `Player` when closed,
    /// `session-plan` U-2, `onboard-plan` U-4, `liveui-plan` L-1).
    #[must_use]
    pub fn visible_tabs(&self) -> &'static [ActiveTab] {
        if self.player_open {
            &[
                ActiveTab::Live,
                ActiveTab::Sessions,
                ActiveTab::Player,
                ActiveTab::Settings,
            ]
        } else {
            &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Settings]
        }
    }

    /// Switches directly to `tab` if it is currently visible, applying the same cleanup as
    /// [`Self::cycle_tab`] (`pending_trash` and `pending_key_remove` cleared, M-6).
    pub fn select_tab(&mut self, tab: ActiveTab) -> bool {
        if !self.visible_tabs().contains(&tab) {
            return false;
        }
        if tab != self.active_tab {
            self.active_tab = tab;
            self.pending_trash = None;
            self.settings_tab.pending_key_remove = None;
            true
        } else {
            false
        }
    }

    /// Cycles to the next (`forward = true`) or previous (`forward = false`) visible tab.
    pub fn cycle_tab(&mut self, forward: bool) -> bool {
        let tabs = self.visible_tabs();
        let cur = tabs.iter().position(|&t| t == self.active_tab).unwrap_or(0);
        let next = if forward {
            (cur + 1) % tabs.len()
        } else {
            (cur + tabs.len() - 1) % tabs.len()
        };
        self.select_tab(tabs[next])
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

    /// Returns disjoint mutable references to the spinner state and hit map for rendering.
    pub(crate) fn throbber_and_hit_map_mut(&mut self) -> (&mut ThrobberState, &mut HitMap) {
        (&mut self.throbber_state, &mut self.hit_map)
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

    /// Returns whether the Live notes pane preference is enabled (`tui.json` `notes_pane`, L-6).
    #[must_use]
    pub fn notes_pane(&self) -> bool {
        self.notes_pane
    }

    /// Sets whether the Live notes pane preference is enabled (`tui.json` `notes_pane`, L-6).
    pub fn set_notes_pane(&mut self, visible: bool) {
        self.notes_pane = visible;
        if !visible {
            self.notes_pane_temp_shown = false;
            self.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns `true` when `notes_view` contains at least one keynote, a non-idle summary,
    /// or a non-idle brief review status.
    #[must_use]
    pub fn has_notes_content(&self) -> bool {
        !self.notes_view.keynotes.is_empty()
            || !matches!(self.notes_view.summary, SummaryState::Idle)
            || !matches!(self.notes_view.review, ReviewState::Idle)
    }

    /// Returns `true` when the Live notes pane should be shown if terminal space permits (L-6, L-8).
    ///
    /// When automatic live notes are disabled (`Live notes Off`) and there are no keynotes or
    /// summary to show yet, the pane takes no space even if `notes_pane == true`, unless revealed
    /// explicitly via `n` or `F8`.
    #[must_use]
    pub fn should_show_notes_pane(&self) -> bool {
        if self.notes_pane_temp_shown {
            return true;
        }
        if !self.notes_pane {
            return false;
        }
        self.settings_status.notes_enabled || self.has_notes_content()
    }

    /// Returns `true` when the Live notes pane is currently visible on screen (L-7).
    #[must_use]
    pub fn is_notes_pane_visible(&self) -> bool {
        self.should_show_notes_pane() && self.notes_pane_rendered.unwrap_or(true)
    }

    /// Records whether the latest frame actually rendered the Live notes pane (L-3, L-4, L-7, L-10).
    ///
    /// Resets [`LiveFocus`] to [`LiveFocus::Translation`] whenever the pane is hidden.
    pub(crate) fn set_notes_pane_rendered(&mut self, rendered: bool) {
        self.notes_pane_rendered = Some(rendered);
        if !rendered {
            self.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns the effective focus inside the Live tab (always `Translation` if notes are hidden, L-7).
    #[must_use]
    pub fn live_focus(&self) -> LiveFocus {
        if self.is_notes_pane_visible() {
            self.live_focus
        } else {
            LiveFocus::Translation
        }
    }

    /// Updates the focused pane inside the Live tab (`LiveFocus::Notes` ignored when hidden, L-7).
    pub fn set_live_focus(&mut self, focus: LiveFocus) -> bool {
        let target = if focus == LiveFocus::Notes && !self.is_notes_pane_visible() {
            LiveFocus::Translation
        } else {
            focus
        };
        let changed = self.live_focus != target;
        self.live_focus = target;
        changed
    }

    /// Toggles the Live notes pane (`n` / Korean IME `n`-key alias) and schedules saving
    /// `notes_pane` to `tui.json` (L-6).
    pub fn toggle_notes_pane(&mut self) -> bool {
        if self.should_show_notes_pane() {
            self.notes_pane = false;
            self.notes_pane_temp_shown = false;
            self.live_focus = LiveFocus::Translation;
        } else {
            self.notes_pane = true;
            // When Live notes is Off and empty, temp_shown reveals the N-C2 notice (L-6).
            self.notes_pane_temp_shown =
                !self.settings_status.notes_enabled && !self.has_notes_content();
        }
        self.pending_notes_pane_save = Some(self.notes_pane);
        true
    }

    /// Takes a pending `notes_pane` value to persist into `tui.json`, if toggled via `n` (L-6).
    pub fn take_pending_notes_pane_save(&mut self) -> Option<bool> {
        self.pending_notes_pane_save.take()
    }

    /// Records the starting column of the value text inside the F10 language panel.
    pub(crate) fn set_lang_panel_value_x(&mut self, x: u16) {
        self.lang_panel_value_x = x;
    }

    /// Returns the starting column of the value text inside the F10 language panel.
    pub(crate) fn lang_panel_value_x(&self) -> u16 {
        self.lang_panel_value_x
    }

    /// Returns `true` when terminal mouse capture should be active (M-9, M-10).
    ///
    /// Disabled whenever `tui.json` sets `"mouse": false` or while the Settings API key input
    /// screen is open so right-click paste and terminal text selection remain native.
    #[must_use]
    pub fn wants_mouse_capture(&self) -> bool {
        if !self.mouse_enabled {
            return false;
        }
        !(self.active_tab == ActiveTab::Settings
            && matches!(self.settings_tab.sub_view, SettingsSubView::KeyInput(_)))
    }

    /// Evaluates whether the active modal (if any) permits a mouse interaction on `target` (M-8).
    fn modal_allows_target(&self, target: HitTarget) -> bool {
        if matches!(target, HitTarget::Key(_) | HitTarget::KeyWith(_, _)) {
            return true;
        }
        if self.rename_input.is_some() {
            return false;
        }
        if self.explorer.is_some() {
            return matches!(target, HitTarget::ExplorerRow(_));
        }
        if self.lang_panel.is_some() {
            return matches!(target, HitTarget::LangPanelRow(_));
        }
        if self.active_tab == ActiveTab::Settings && self.settings_tab.captures_all_keys() {
            return matches!(target, HitTarget::PickerRow(_));
        }
        true
    }

    /// Handles a raw crossterm [`MouseEvent`] against the latest rendered [`HitMap`]
    /// (`liveui-plan` section 5.2, M-1..M-10).
    pub fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) -> (bool, TuiAction) {
        if !self.mouse_enabled {
            return (false, TuiAction::None);
        }
        let Some(input) = self.mouse_tracker.classify(ev, &self.hit_map, now) else {
            return (false, TuiAction::None);
        };
        let target = input.target();

        if !self.modal_allows_target(target) {
            return (false, TuiAction::None);
        }

        match target {
            HitTarget::Key(code) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now)
                }
                MouseInput::Wheel { .. } => (false, TuiAction::None),
            },
            HitTarget::KeyWith(code, modifiers) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    self.handle_key(KeyEvent::new(code, modifiers), now)
                }
                MouseInput::Wheel { .. } => (false, TuiAction::None),
            },
            HitTarget::Tab(tab) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    (self.select_tab(tab), TuiAction::None)
                }
                MouseInput::Wheel { .. } => (false, TuiAction::None),
            },
            HitTarget::LivePane
            | HitTarget::NotesPane
            | HitTarget::ReplyOption(_)
            | HitTarget::LangPanelRow(_) => self.mouse_live(input, now),
            HitTarget::SessionRow(_)
            | HitTarget::ExplorerRow(_)
            | HitTarget::PlayerLine(_)
            | HitTarget::PlayerProgress { .. } => self.mouse_browse(input, now),
            HitTarget::SettingsRow(_) | HitTarget::PickerRow(_) => self.mouse_settings(input, now),
        }
    }

    /// Returns the current work mode label for the status bar.
    #[must_use]
    pub fn display_mode(&self) -> DisplayMode {
        self.display_mode
    }

    /// Sets the displayed work mode label for the status bar.
    pub fn set_display_mode(&mut self, mode: DisplayMode) {
        self.display_mode = mode;
    }

    /// Returns the current microphone mode driven by `SessionUpdate::Mic` (MU-2).
    #[must_use]
    pub fn mic_mode(&self) -> MicMode {
        self.mic_mode
    }

    /// Returns the applied Live Captions microphone option state (MU-2).
    #[must_use]
    pub fn mic_captions_state(&self) -> &MicCaptionsState {
        &self.mic_captions_state
    }

    /// Directly sets the displayed microphone mode and applied state (for unit tests).
    pub fn set_mic_state(&mut self, mode: MicMode, captions: MicCaptionsState) {
        self.mic_mode = mode;
        self.mic_captions_state = captions;
    }

    /// Returns the latest language status driven by `SessionUpdate::Languages` (U-L1, U-L2).
    #[must_use]
    pub fn language_status(&self) -> &LanguageStatus {
        &self.language_status
    }

    /// Directly sets the displayed [`LanguageStatus`] without triggering alerts (for unit tests).
    pub fn set_language_status(&mut self, status: LanguageStatus) {
        self.language_status = status;
    }

    /// Returns `true` when the F10 language selection panel is currently open (U-L1).
    #[must_use]
    pub fn is_lang_panel_open(&self) -> bool {
        self.lang_panel.is_some()
    }

    /// Returns the open F10 language selection panel state, if open (U-L1).
    #[must_use]
    pub fn lang_panel(&self) -> Option<&LangPanelState> {
        self.lang_panel.as_ref()
    }

    /// Returns the active recording badge for the status bar, or `None` when idle.
    #[must_use]
    pub fn recording_badge(&self) -> Option<&RecordingBadge> {
        self.recording_badge.as_ref()
    }

    /// Sets or clears the active recording badge shown on the status bar.
    pub fn set_recording_badge(&mut self, badge: Option<RecordingBadge>) {
        self.recording_badge = badge;
    }

    /// Returns the [`SessionId`] currently being recorded, if any.
    #[must_use]
    pub fn recording_session_id(&self) -> Option<&SessionId> {
        self.recording_session_id.as_ref()
    }

    /// Returns the current session summaries (newest first, driven by `SessionUpdate::List`).
    #[must_use]
    pub fn sessions(&self) -> &[SessionSummary] {
        &self.sessions
    }

    /// Returns the highlighted row index in the Sessions list.
    #[must_use]
    pub fn session_selected(&self) -> usize {
        self.session_selected
    }

    /// Returns the current inline rename input buffer if rename mode (`F6`) is active.
    #[must_use]
    pub fn rename_buffer(&self) -> Option<&str> {
        self.rename_input.as_ref().map(|r| r.buffer.as_str())
    }

    /// Returns the session ID awaiting a second `Delete` confirmation, if any.
    #[must_use]
    pub fn pending_trash_id(&self) -> Option<&SessionId> {
        self.pending_trash.as_ref().map(|p| &p.id)
    }

    /// Returns `true` when the file explorer overlay (`F7`) is open.
    #[must_use]
    pub fn is_explorer_open(&self) -> bool {
        self.explorer.is_some()
    }

    /// Returns an immutable reference to the active file explorer overlay, if open.
    #[must_use]
    pub fn explorer(&self) -> Option<&AudioFileExplorer> {
        self.explorer.as_ref()
    }

    /// Returns a mutable reference to the active file explorer overlay, if open.
    pub fn explorer_mut(&mut self) -> Option<&mut AudioFileExplorer> {
        self.explorer.as_mut()
    }

    /// Returns the current [`PlayerStatus`] pushed by `SessionUpdate::Player`.
    #[must_use]
    pub fn player_status(&self) -> &PlayerStatus {
        &self.player_status
    }

    /// Returns the transcript lines loaded for the open player session.
    #[must_use]
    pub fn player_transcript(&self) -> &[TranscriptLine] {
        &self.player_transcript
    }

    /// Returns whether the player transcript view is currently following `current_line`.
    #[must_use]
    pub fn is_player_following(&self) -> bool {
        self.player_follow
    }

    /// Returns the currently selected transcript line index in the Player screen.
    #[must_use]
    pub fn player_selected(&self) -> usize {
        self.player_selected
    }

    /// Returns the latest notice/error emitted by [`SessionBackend`], if any.
    #[must_use]
    pub fn session_alert(&self) -> Option<&AlertLine> {
        self.session_alert.as_ref()
    }

    /// Returns the formatted history rows in chronological order (oldest first).
    #[must_use]
    pub fn rows(&self) -> &[FormattedRow] {
        &self.rows
    }

    /// Returns whether the history viewport is currently following the newest entry.
    #[must_use]
    pub fn is_following(&self) -> bool {
        self.follow
    }

    /// Returns the current top scroll line offset inside the virtual history buffer.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// Returns `true` when the structured reply area is visible.
    #[must_use]
    pub fn is_reply_open(&self) -> bool {
        self.reply_open && !self.reply_generating
    }

    /// Returns `true` while a reply suggestion is being generated.
    #[must_use]
    pub fn is_reply_generating(&self) -> bool {
        self.reply_generating
    }

    /// Returns the currently loaded structured reply `(text, optional_gloss)` pairs.
    #[must_use]
    pub fn reply_options(&self) -> &[(String, Option<String>)] {
        &self.reply_options
    }

    /// Returns the index of the reply option currently showing `"Copied"`, if any.
    #[must_use]
    pub fn copied_index(&self) -> Option<usize> {
        self.copied_index
    }

    /// Returns the deadline when the `"Copied"` indicator expires, if active.
    #[must_use]
    pub fn copied_until(&self) -> Option<Instant> {
        self.copied_until
    }

    /// Returns the earliest active timer deadline (copy feedback expiry, reply/settings spinner tick,
    /// or 3-second trash/key-delete confirmation expiry), or `None` when no timer is active.
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for candidate in [
            self.copied_until,
            self.next_spinner_tick,
            self.pending_trash.as_ref().map(|p| p.expires_at),
            self.settings_tab.pending_key_remove,
        ]
        .into_iter()
        .flatten()
        {
            earliest = Some(match earliest {
                Some(cur) => cur.min(candidate),
                None => candidate,
            });
        }
        earliest
    }

    /// Returns a reference to the reply spinner state.
    #[must_use]
    pub fn throbber_state(&self) -> &ThrobberState {
        &self.throbber_state
    }

    /// Returns a mutable reference to the reply spinner state for `StatefulWidget` rendering.
    pub fn throbber_state_mut(&mut self) -> &mut ThrobberState {
        &mut self.throbber_state
    }

    /// Returns the formatted cost text (`"Today $0.05"` or `"Cost unknown"`, U-5).
    #[must_use]
    pub fn cost_text(&self) -> String {
        format_cost_line(&self.last_stats)
    }

    /// Returns the formatted cost / key-missing label for the status bar (U-5).
    #[must_use]
    pub fn status_bar_cost_text(&self) -> String {
        if !self.has_api_key() {
            if self.last_stats.unpriced_model_seen {
                format!("{NO_API_KEY_STATUS_TEXT} · {}", self.cost_text())
            } else {
                NO_API_KEY_STATUS_TEXT.to_string()
            }
        } else {
            self.cost_text()
        }
    }

    /// Returns the latest known [`SettingsStatus`] snapshot.
    #[must_use]
    pub fn settings_status(&self) -> &SettingsStatus {
        &self.settings_status
    }

    /// Updates the displayed [`SettingsStatus`] snapshot (marking API key presence as known).
    pub fn set_settings_status(&mut self, status: SettingsStatus) {
        self.settings_status = status;
        self.key_state_known = true;
    }

    /// Returns `true` unless a [`SettingsStatus`] with `key: None` has been applied (U-5).
    #[must_use]
    pub fn has_api_key(&self) -> bool {
        !self.key_state_known || self.settings_status.key.is_some()
    }

    /// Returns the Settings tab UI state (U-4).
    #[must_use]
    pub fn settings_tab(&self) -> &SettingsTabState {
        &self.settings_tab
    }

    /// Returns a mutable reference to the Settings tab UI state (U-4).
    pub fn settings_tab_mut(&mut self) -> &mut SettingsTabState {
        &mut self.settings_tab
    }

    /// Returns the executable path string displayed at the bottom of the Settings tab (U-4).
    #[must_use]
    pub fn exe_path_display(&self) -> &str {
        &self.exe_path_display
    }

    /// Sets the executable path string displayed at the bottom of the Settings tab (U-4).
    pub fn set_exe_path_display(&mut self, path: impl Into<String>) {
        self.exe_path_display = path.into();
    }

    /// Returns the latest [`NotesView`] snapshot pushed by the pipeline (`notes-plan` N-U2).
    #[must_use]
    pub fn notes_view(&self) -> &NotesView {
        &self.notes_view
    }

    /// Returns the latest [`ExportState`] for the current note (`notes-plan` N-C7).
    #[must_use]
    pub fn notes_export(&self) -> &ExportState {
        &self.notes_export
    }

    /// Returns the latest pending-review count pushed to the UI (`review-plan` 4.1, R-18).
    #[must_use]
    pub fn review_status(&self) -> ReviewStatus {
        self.review_status
    }

    /// Returns whether the Notes tab viewport is currently following the bottom (`notes-plan` N-U3).
    #[must_use]
    pub fn is_notes_following(&self) -> bool {
        self.notes_follow
    }

    /// Returns the current top scroll line offset on the Notes tab (`notes-plan` N-U3).
    #[must_use]
    pub fn notes_scroll_top(&self) -> usize {
        self.notes_scroll_top
    }

    /// Returns whether global hotkey registration failed.
    #[must_use]
    pub fn hotkey_failed(&self) -> bool {
        self.hotkey_failed
    }

    /// Marks global hotkey registration failure so the status fallback displays it.
    pub fn mark_hotkey_failed(&mut self) {
        self.hotkey_failed = true;
    }

    /// Resolves the highest-priority alert/status line above the footer on the Live screen,
    /// including session notices/errors when present:
    /// 1. Source error -> 2. Reply error -> 3. Session error -> 4. Source warning -> 5. Notice
    ///    -> 6. Session notice -> 7. Raw reply -> 8. Status fallback.
    #[must_use]
    pub fn active_alert(&self) -> Option<AlertLine> {
        if !self.source_banner.is_empty() && self.source_banner_error {
            return Some(AlertLine {
                text: self.source_banner.clone(),
                is_error: true,
                is_raw: false,
            });
        }
        if self.reply_plain_is_error && !self.reply_plain_text.is_empty() {
            return Some(AlertLine {
                text: self.reply_plain_text.clone(),
                is_error: true,
                is_raw: false,
            });
        }
        if let Some(ref alert) = self.session_alert {
            if alert.is_error && !alert.text.is_empty() {
                return Some(alert.clone());
            }
        }
        if !self.source_banner.is_empty() && !self.source_banner_error {
            return Some(AlertLine {
                text: self.source_banner.clone(),
                is_error: false,
                is_raw: false,
            });
        }
        if !self.notice_text.is_empty() {
            return Some(AlertLine {
                text: self.notice_text.clone(),
                is_error: false,
                is_raw: false,
            });
        }
        if let Some(ref alert) = self.session_alert {
            if !alert.text.is_empty() {
                return Some(alert.clone());
            }
        }
        if !self.reply_open
            && !self.reply_generating
            && self.reply_plain_is_raw
            && !self.reply_plain_text.is_empty()
        {
            return Some(AlertLine {
                text: self.reply_plain_text.clone(),
                is_error: false,
                is_raw: true,
            });
        }
        // R4-2: Hide PARTIAL_OFF_TEXT when translation is disabled by mode (Transcribe/RecordOnly),
        // while keeping hotkey registration failure and notices visible.
        let status = if self.display_mode == DisplayMode::Translate {
            format_status_line(&self.last_stats, self.hotkey_failed)
        } else {
            let mut masked_stats = self.last_stats.clone();
            masked_stats.partial_translation_on = true;
            format_status_line(&masked_stats, self.hotkey_failed)
        };
        if !status.is_empty() {
            return Some(AlertLine {
                text: status,
                is_error: false,
                is_raw: false,
            });
        }
        None
    }

    fn is_same_language_in_translate(&self) -> bool {
        self.display_mode == DisplayMode::Translate
            && matches!(
                self.language_status.caption,
                CaptionLocaleState::Set(loc) if loc.lang() == self.language_status.target
            )
    }

    /// Applies a single [`SessionUpdate`] from [`rtt_session_core::SessionBackend`], returning
    /// `true` if any visible UI state changed.
    pub fn apply_session_update(&mut self, update: SessionUpdate) -> bool {
        match update {
            SessionUpdate::Mode(mode) => {
                let prev_same = self.is_same_language_in_translate();
                let next = DisplayMode::from(mode);
                let mut changed = self.display_mode != next;
                self.display_mode = next;
                let now_same = self.is_same_language_in_translate();
                if now_same && !prev_same {
                    self.session_alert = Some(AlertLine {
                        text: "Caption language and target language are the same, so nothing is translated"
                            .to_string(),
                        is_error: false,
                        is_raw: false,
                    });
                    self.lang_alert_active = true;
                    changed = true;
                } else if !now_same && self.lang_alert_active {
                    self.session_alert = None;
                    self.lang_alert_active = false;
                    changed = true;
                }
                changed
            }
            SessionUpdate::Recording(status) => match status {
                RecordingStatus::Idle => {
                    let changed =
                        self.recording_badge.is_some() || self.recording_session_id.is_some();
                    self.recording_badge = None;
                    self.recording_session_id = None;
                    self.level_history = [0.0; 3];
                    self.mic_level_history = [0.0; 3];
                    changed
                }
                RecordingStatus::Active {
                    session,
                    name,
                    part: _,
                    elapsed_ms,
                    level,
                    mic_level,
                } => {
                    let sample = normalize_level(level);
                    self.level_history = [self.level_history[1], self.level_history[2], sample];
                    let mic_level_bars = match mic_level {
                        Some(ml) => {
                            let ms = normalize_level(ml);
                            self.mic_level_history =
                                [self.mic_level_history[1], self.mic_level_history[2], ms];
                            Some(self.mic_level_history)
                        }
                        None => {
                            self.mic_level_history = [0.0; 3];
                            None
                        }
                    };
                    let next_badge = RecordingBadge {
                        name,
                        elapsed_ms,
                        level_bars: self.level_history,
                        mic_level_bars,
                    };
                    let changed = self.recording_badge.as_ref() != Some(&next_badge)
                        || self.recording_session_id.as_ref() != Some(&session);
                    self.recording_session_id = Some(session);
                    self.recording_badge = Some(next_badge);
                    changed
                }
            },
            SessionUpdate::List(list) => {
                let changed = self.sessions != list;
                self.sessions = list;
                if self.sessions.is_empty() {
                    self.session_selected = 0;
                    self.session_scroll_top = 0;
                } else if self.session_selected >= self.sessions.len() {
                    self.session_selected = self.sessions.len() - 1;
                }
                if let Some(ref pending) = self.pending_trash {
                    if !self.sessions.iter().any(|s| s.id == pending.id) {
                        self.pending_trash = None;
                    }
                }
                changed
            }
            SessionUpdate::Player(status) => {
                let was_open = matches!(self.player_status, PlayerStatus::Open { .. });
                let changed = self.player_status != status;
                match &status {
                    PlayerStatus::Closed => {
                        self.player_open = false;
                        self.player_transcript.clear();
                        self.player_selected = 0;
                        self.player_scroll_top = 0;
                        self.player_follow = true;
                        if self.active_tab == ActiveTab::Player {
                            self.active_tab = ActiveTab::Sessions;
                        }
                    }
                    PlayerStatus::Open { current_line, .. } => {
                        self.player_open = true;
                        if !was_open {
                            self.active_tab = ActiveTab::Player;
                            self.player_follow = true;
                            self.player_scroll_top = 0;
                            self.explorer = None;
                            self.rename_input = None;
                            self.pending_trash = None;
                        }
                        if self.player_follow {
                            if let Some(idx) = current_line {
                                self.player_selected = *idx;
                            }
                        }
                    }
                }
                self.player_status = status;
                changed || !was_open
            }
            SessionUpdate::Transcript(lines) => {
                let changed = self.player_transcript != lines;
                self.player_transcript = lines;
                if self.player_transcript.is_empty() {
                    self.player_selected = 0;
                    self.player_scroll_top = 0;
                } else if self.player_follow {
                    if let PlayerStatus::Open {
                        current_line: Some(idx),
                        ..
                    } = &self.player_status
                    {
                        self.player_selected = (*idx).min(self.player_transcript.len() - 1);
                    } else {
                        self.player_selected =
                            self.player_selected.min(self.player_transcript.len() - 1);
                    }
                } else {
                    self.player_selected =
                        self.player_selected.min(self.player_transcript.len() - 1);
                }
                changed
            }
            SessionUpdate::TranscriptUpsert(line) => {
                if let Some(existing) = self
                    .player_transcript
                    .iter_mut()
                    .find(|t| t.sentence == line.sentence)
                {
                    if *existing == line {
                        return false;
                    }
                    *existing = line;
                } else {
                    self.player_transcript.push(line);
                }
                self.player_transcript
                    .sort_by_key(|t| (t.pos.part, t.pos.offset_ms, t.sentence));
                if self.player_selected >= self.player_transcript.len()
                    && !self.player_transcript.is_empty()
                {
                    self.player_selected = self.player_transcript.len() - 1;
                }
                true
            }
            SessionUpdate::Notice(text) => {
                let next = if text.is_empty() {
                    None
                } else {
                    Some(AlertLine {
                        text,
                        is_error: false,
                        is_raw: false,
                    })
                };
                let changed = self.session_alert != next;
                self.session_alert = next;
                self.lang_alert_active = false;
                changed
            }
            SessionUpdate::Mic { mode, captions } => {
                let changed = self.mic_mode != mode || self.mic_captions_state != captions;
                self.mic_mode = mode;
                self.mic_captions_state = captions;
                changed
            }
            SessionUpdate::Languages(status) => {
                let prev_same = self.is_same_language_in_translate();
                let prev_caption = self.language_status.caption.clone();
                let mut changed = self.language_status != status;
                self.language_status = status;

                match self.language_status.caption.clone() {
                    CaptionLocaleState::NeedsRestart { to } => {
                        if prev_caption != self.language_status.caption {
                            let name = to.lang().label();
                            self.session_alert = Some(AlertLine {
                                text: format!("Restart Live Captions to switch to {name}"),
                                is_error: false,
                                is_raw: false,
                            });
                            self.lang_alert_active = true;
                            changed = true;
                        }
                    }
                    CaptionLocaleState::Failed { to, reason } => {
                        if prev_caption != self.language_status.caption {
                            let name = to.lang().label();
                            self.session_alert = Some(AlertLine {
                                text: format!("Could not switch to {name}: {reason}"),
                                is_error: true,
                                is_raw: false,
                            });
                            self.lang_alert_active = true;
                            changed = true;
                        }
                    }
                    CaptionLocaleState::Set(_) => {
                        let now_same = self.is_same_language_in_translate();
                        if now_same && !prev_same {
                            self.session_alert = Some(AlertLine {
                                text: "Caption language and target language are the same, so nothing is translated"
                                    .to_string(),
                                is_error: false,
                                is_raw: false,
                            });
                            self.lang_alert_active = true;
                            changed = true;
                        } else if !now_same && self.lang_alert_active {
                            self.session_alert = None;
                            self.lang_alert_active = false;
                            changed = true;
                        }
                    }
                    CaptionLocaleState::Applying { .. } | CaptionLocaleState::Unknown => {
                        if self.lang_alert_active {
                            self.session_alert = None;
                            self.lang_alert_active = false;
                            changed = true;
                        }
                    }
                }
                changed
            }
            SessionUpdate::Error(text) => {
                let next = if text.is_empty() {
                    None
                } else {
                    Some(AlertLine {
                        text,
                        is_error: true,
                        is_raw: false,
                    })
                };
                let changed = self.session_alert != next;
                self.session_alert = next;
                self.lang_alert_active = false;
                changed
            }
        }
    }

    /// Applies a batch of [`SessionUpdate`]s and returns `true` if any update changed UI state.
    pub fn apply_session_updates<I>(&mut self, updates: I) -> bool
    where
        I: IntoIterator<Item = SessionUpdate>,
    {
        let mut changed = false;
        for update in updates {
            if self.apply_session_update(update) {
                changed = true;
            }
        }
        changed
    }

    /// Applies one [`UiUpdate`] to the live screen state.
    pub fn apply_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::HistoryLoaded(entries) => {
                for entry in &entries {
                    self.max_seen_id = Some(match self.max_seen_id {
                        Some(prev) => prev.max(entry.id),
                        None => entry.id,
                    });
                }
                let start = self.history_index.load(&entries);
                let mut rows = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut row_meta = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut seen: HashMap<SentenceId, usize> = HashMap::new();
                for entry in &entries[start..] {
                    let row = format_entry(entry, self.local_offset);
                    if let Some(&pos) = seen.get(&entry.id) {
                        rows[pos] = row;
                        row_meta[pos] = (entry.id, entry.state);
                    } else {
                        seen.insert(entry.id, rows.len());
                        rows.push(row);
                        row_meta.push((entry.id, entry.state));
                    }
                }
                self.rows = rows;
                self.row_meta = row_meta;
                if self.live_floor > SentenceId(0) {
                    self.retain_rows_from_floor();
                }
                self.follow = true;
                self.pending_evicted_rows = 0;
            }
            UiUpdate::EntryUpsert(entry) => {
                self.max_seen_id = Some(match self.max_seen_id {
                    Some(prev) => prev.max(entry.id),
                    None => entry.id,
                });
                if entry.id < self.live_floor {
                    return;
                }
                let row = format_entry(&entry, self.local_offset);
                match self.history_index.upsert(entry.id) {
                    UpsertAction::Replaced { index } => {
                        if index < self.rows.len() {
                            self.rows[index] = row;
                            self.row_meta[index] = (entry.id, entry.state);
                        }
                    }
                    UpsertAction::Appended { evicted } => {
                        if evicted > 0 {
                            let drop_n = evicted.min(self.rows.len());
                            self.rows.drain(0..drop_n);
                            self.row_meta.drain(0..drop_n);
                            if !self.follow {
                                self.pending_evicted_rows =
                                    self.pending_evicted_rows.saturating_add(drop_n);
                            }
                        }
                        self.rows.push(row);
                        self.row_meta.push((entry.id, entry.state));
                    }
                }
            }
            UiUpdate::Reply(reply_state) => {
                self.apply_reply(&reply_state);
            }
            UiUpdate::Stats(stats) => {
                self.last_stats = stats;
            }
            UiUpdate::Source(status) => {
                let (banner, is_error) = format_source_banner(&status);
                self.source_banner = banner;
                self.source_banner_error = is_error;
            }
            UiUpdate::Notice(text) => {
                self.notice_text = text;
            }
            UiUpdate::Notes(mut view) => {
                if view.id != self.notes_view.id {
                    self.notes_follow = true;
                    self.notes_scroll_top = 0;
                    if view.id.is_none() {
                        self.notes_export = ExportState::Local;
                    }
                    self.last_pipeline_review = view.review.clone();
                } else if view.review != self.last_pipeline_review {
                    self.last_pipeline_review = view.review.clone();
                } else {
                    // Preserve any asynchronous NotesReview state pushed by NotesService
                    // when pipeline refreshes lines/keynotes without changing review state.
                    view.review = self.notes_view.review.clone();
                }
                self.notes_view = view;
            }
            UiUpdate::NotesExport(export) => {
                self.notes_export = export;
            }
            UiUpdate::NotesReview { id, state } => {
                if self.notes_view.id.as_ref() == Some(&id) {
                    self.notes_view.review = state;
                }
            }
            UiUpdate::ReviewStatus(status) => {
                self.review_status = status;
            }
        }
    }

    fn apply_reply(&mut self, state: &ReplyState) {
        self.copied_index = None;
        self.copied_until = None;
        match format_reply_state(state) {
            FormattedReply::Idle => {
                self.reply_open = false;
                self.reply_generating = false;
                self.next_spinner_tick = None;
                self.reply_plain_text.clear();
                self.reply_plain_is_error = false;
                self.reply_plain_is_raw = false;
            }
            FormattedReply::Generating => {
                self.reply_open = false;
                if !self.reply_generating {
                    self.throbber_state = ThrobberState::default();
                    self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                }
                self.reply_generating = true;
                self.reply_plain_text.clear();
                self.reply_plain_is_error = false;
                self.reply_plain_is_raw = false;
            }
            FormattedReply::Structured { replies } => {
                self.reply_generating = false;
                self.next_spinner_tick = None;
                self.reply_plain_text.clear();
                self.reply_plain_is_error = false;
                self.reply_plain_is_raw = false;
                self.reply_options = replies;
                self.reply_open = true;
            }
            FormattedReply::Raw { text } => {
                self.reply_open = false;
                self.reply_generating = false;
                self.next_spinner_tick = None;
                self.reply_plain_text = text;
                self.reply_plain_is_error = false;
                self.reply_plain_is_raw = true;
            }
            FormattedReply::Failed { message } => {
                self.reply_open = false;
                self.reply_generating = false;
                self.next_spinner_tick = None;
                self.reply_plain_text = message;
                self.reply_plain_is_error = true;
                self.reply_plain_is_raw = false;
            }
        }
    }

    /// Updates scroll geometry metrics computed by the renderer for the Live screen and returns
    /// the effective `scroll_top` offset to draw.
    pub(crate) fn sync_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.last_total_lines = total_lines;
        self.last_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);

        if self.pending_evicted_rows > 0 {
            let approx_evicted_lines = self.pending_evicted_rows.saturating_mul(3);
            self.scroll_top = self.scroll_top.saturating_sub(approx_evicted_lines);
            self.pending_evicted_rows = 0;
        }

        if self.follow || self.scroll_top > max_scroll {
            self.scroll_top = max_scroll;
        }
        self.scroll_top
    }

    /// Updates Sessions list scroll geometry so `session_selected` stays inside the viewport.
    pub(crate) fn sync_session_list_scroll(&mut self, viewport_height: usize) -> usize {
        self.session_viewport_height = viewport_height;
        let total = self.sessions.len();
        if viewport_height == 0 || total == 0 {
            self.session_scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.session_selected < self.session_scroll_top {
            self.session_scroll_top = self.session_selected;
        } else if self.session_selected >= self.session_scroll_top.saturating_add(viewport_height) {
            self.session_scroll_top = self
                .session_selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.session_scroll_top = self.session_scroll_top.min(max_scroll);
        self.session_scroll_top
    }

    /// Updates Player transcript scroll geometry so the focused line range stays inside the viewport.
    pub(crate) fn sync_player_scroll(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
        focus_range: Option<(usize, usize)>,
    ) -> usize {
        if viewport_height == 0 || total_lines == 0 {
            self.player_scroll_top = 0;
            return 0;
        }
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if let Some((start, end)) = focus_range {
            if start < self.player_scroll_top {
                self.player_scroll_top = start;
            } else if end > self.player_scroll_top.saturating_add(viewport_height) {
                self.player_scroll_top = end.saturating_sub(viewport_height);
            }
        }
        self.player_scroll_top = self.player_scroll_top.min(max_scroll);
        self.player_scroll_top
    }

    /// Updates Notes tab scroll geometry computed by the renderer and returns the effective
    /// `notes_scroll_top` offset (`notes-plan` N-U3).
    pub(crate) fn sync_notes_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.notes_total_lines = total_lines;
        self.notes_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if self.notes_follow || self.notes_scroll_top > max_scroll {
            self.notes_scroll_top = max_scroll;
        }
        self.notes_scroll_top
    }

    /// Advances active timers:
    /// - Expires the 1-second `"Copied"` feedback indicator when `copied_until` is reached.
    /// - Advances the reply spinner every [`SPINNER_TICK_INTERVAL`] **only** while reply
    ///   generation is in progress (`reply_generating == true`).
    /// - Expires the 3-second two-step session trash confirmation when `pending_trash.expires_at`
    ///   is reached (U-6).
    ///
    /// Returns `true` if state changed and a redraw is required.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(deadline) = self.copied_until {
            if now >= deadline {
                self.copied_index = None;
                self.copied_until = None;
                changed = true;
            }
        }
        if let Some(ref pending) = self.pending_trash {
            if now >= pending.expires_at {
                self.pending_trash = None;
                changed = true;
            }
        }
        if self.settings_tab.expire_timers(now) {
            changed = true;
        }
        if self.reply_generating || self.settings_tab.is_busy() {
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
        changed
    }

    /// Applies one [`SettingsUpdate`] from [`rtt_session_core::SettingsBackend`] (U-2, U-3, U-4).
    ///
    /// Returns `(changed, follow_up_command)` where `follow_up_command` (e.g. second probe or
    /// `SettingsCommand::Apply`) should be dispatched back to the settings backend.
    pub fn apply_settings_update(
        &mut self,
        update: SettingsUpdate,
    ) -> (bool, Option<SettingsCommand>) {
        match update {
            SettingsUpdate::Status(status) => {
                let changed = !self.key_state_known || self.settings_status != status;
                self.settings_status = status;
                self.key_state_known = true;
                if self.settings_tab.pending_enable_review {
                    self.settings_tab.pending_enable_review = false;
                    if !self.settings_status.notes_review {
                        return (true, Some(SettingsCommand::SetReview(true)));
                    }
                }
                (changed, None)
            }
            SettingsUpdate::Applied(status) => {
                self.settings_status = status;
                self.key_state_known = true;
                self.settings_tab.sub_view = SettingsSubView::Overview;
                self.settings_tab.alert = None;
                self.settings_tab.pending_key_remove = None;
                if !self.reply_generating {
                    self.next_spinner_tick = None;
                }
                (true, None)
            }
            SettingsUpdate::Busy(task) => {
                if let SettingsSubView::KeyInput(ref mut input) = self.settings_tab.sub_view {
                    if task == SettingsTask::Listing {
                        input.set_busy(true);
                    }
                } else if let SettingsSubView::ModelPicker(ref mut picker) =
                    self.settings_tab.sub_view
                {
                    let _ = picker.apply_settings_update(&SettingsUpdate::Busy(task));
                }
                self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                (true, None)
            }
            SettingsUpdate::Models {
                pending,
                chat,
                speech,
                ..
            } => {
                let speech_count = speech.len();
                match self.settings_tab.sub_view {
                    SettingsSubView::KeyInput(_) => {
                        let picker = ModelPickerState::new(
                            ModelPurpose::Translate,
                            pending,
                            chat,
                            speech_count,
                            None,
                        );
                        self.settings_tab.sub_view = SettingsSubView::ModelPicker(picker);
                        if !self.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        (true, None)
                    }
                    SettingsSubView::LoadingModels { purpose } => {
                        let initial = match purpose {
                            ModelPurpose::Translate => {
                                self.settings_status.translate_model.as_str()
                            }
                            ModelPurpose::Reply => self.settings_status.reply_model.as_str(),
                            ModelPurpose::Notes => self.settings_status.notes_model.as_str(),
                        };
                        let picker = ModelPickerState::new(
                            purpose,
                            false,
                            chat,
                            speech_count,
                            Some(initial),
                        );
                        self.settings_tab.sub_view = SettingsSubView::ModelPicker(picker);
                        if !self.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        (true, None)
                    }
                    _ => (false, None),
                }
            }
            SettingsUpdate::Probed {
                purpose,
                model,
                latency_ms,
            } => {
                match purpose {
                    ModelPurpose::Translate => {
                        self.settings_tab.translate_probe = Some((model.clone(), latency_ms));
                    }
                    ModelPurpose::Reply => {
                        self.settings_tab.reply_probe = Some((model.clone(), latency_ms));
                    }
                    ModelPurpose::Notes => {
                        if model.is_empty() {
                            self.settings_tab.notes_probe = None;
                        } else {
                            self.settings_tab.notes_probe = Some((model.clone(), latency_ms));
                        }
                    }
                }
                if let SettingsSubView::ModelPicker(ref mut picker) = self.settings_tab.sub_view {
                    let update_ref = SettingsUpdate::Probed {
                        purpose,
                        model,
                        latency_ms,
                    };
                    let (changed, result) = picker.apply_settings_update(&update_ref);
                    return match result {
                        ModelPickerUpdateResult::None => (changed, None),
                        ModelPickerUpdateResult::SendNext(cmd) => {
                            self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                            (true, Some(cmd))
                        }
                        ModelPickerUpdateResult::Applied(status) => {
                            self.settings_status = status;
                            self.key_state_known = true;
                            self.settings_tab.sub_view = SettingsSubView::Overview;
                            (true, None)
                        }
                    };
                }
                (true, None)
            }
            SettingsUpdate::Failed { task, reason } => {
                if !self.reply_generating {
                    self.next_spinner_tick = None;
                }
                if task == SettingsTask::SavingNotes {
                    self.settings_tab.pending_enable_review = false;
                }
                match &mut self.settings_tab.sub_view {
                    SettingsSubView::KeyInput(input) if task == SettingsTask::Listing => {
                        input.set_error(reason);
                        (true, None)
                    }
                    SettingsSubView::LoadingModels { .. } if task == SettingsTask::Listing => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        self.settings_tab.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                    SettingsSubView::LoadingDestinations
                        if task == SettingsTask::ListingDestinations =>
                    {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        self.settings_tab.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                    SettingsSubView::LoadingReviewDatabases { .. }
                        if task == SettingsTask::ListingReviewDatabases =>
                    {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        self.settings_tab.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                    SettingsSubView::ModelPicker(picker)
                        if matches!(task, SettingsTask::Probing(_) | SettingsTask::Applying) =>
                    {
                        let _ =
                            picker.apply_settings_update(&SettingsUpdate::Failed { task, reason });
                        (true, None)
                    }
                    _ => {
                        self.settings_tab.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                }
            }
            SettingsUpdate::Destinations { items, problems } => {
                if matches!(
                    self.settings_tab.sub_view,
                    SettingsSubView::LoadingDestinations
                ) {
                    let picker = DestinationPickerState::new(
                        items,
                        problems,
                        &self.settings_status.notes_export,
                    );
                    self.settings_tab.sub_view = SettingsSubView::DestinationPicker(picker);
                    if !self.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    (true, None)
                } else {
                    (false, None)
                }
            }
            SettingsUpdate::ReviewDatabases { items, problems } => {
                if let SettingsSubView::LoadingReviewDatabases {
                    enable_after_select,
                } = self.settings_tab.sub_view
                {
                    let current_db_id = match &self.settings_status.notes_export {
                        NotesExport::Notion { review_db, .. } => review_db.as_deref(),
                        _ => None,
                    };
                    let picker = ReviewDbPickerState::new(
                        items,
                        problems,
                        current_db_id,
                        enable_after_select,
                    );
                    self.settings_tab.sub_view = SettingsSubView::ReviewDbPicker(picker);
                    if !self.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    (true, None)
                } else {
                    (false, None)
                }
            }
        }
    }

    /// Handles a bracketed paste (`Event::Paste`) event for the active screen (U-2, U-3).
    pub fn handle_paste(&mut self, text: &str) -> bool {
        if self.active_tab == ActiveTab::Settings {
            return match &mut self.settings_tab.sub_view {
                SettingsSubView::KeyInput(input) => input.handle_paste(text),
                SettingsSubView::ModelPicker(picker) => picker.handle_paste(text),
                _ => false,
            };
        }
        false
    }

    /// Returns the monotonic live-view floor (`SentenceId` below which incoming upserts are dropped).
    #[must_use]
    pub fn live_floor(&self) -> SentenceId {
        self.live_floor
    }

    /// Clears completed sentences from the live view while preserving any contiguous trailing
    /// `EntryState::Open` sentences, resets scroll to bottom-follow, closes the reply dock,
    /// advances the monotonic `live_floor`, and returns `keep_from` for [`UiCommand::ClearLive`]
    /// (docs/live-clear-plan.md 3.3, L-2, L-3).
    pub fn clear_live(&mut self) -> SentenceId {
        let mut trailing_open_start: Option<usize> = None;
        for idx in (0..self.row_meta.len()).rev() {
            if self.row_meta[idx].1 == EntryState::Open {
                trailing_open_start = Some(idx);
            } else {
                break;
            }
        }

        let keep_from = match trailing_open_start {
            Some(idx) => self.row_meta[idx].0,
            None => match self.max_seen_id {
                Some(max_id) => max_id.next(),
                None => SentenceId(0),
            },
        };

        if keep_from > self.live_floor {
            self.live_floor = keep_from;
        }
        self.retain_rows_from_floor();

        self.follow = true;
        self.scroll_top = 0;
        self.pending_evicted_rows = 0;

        self.reply_open = false;
        self.reply_generating = false;
        self.next_spinner_tick = None;
        self.reply_options.clear();
        self.reply_plain_text.clear();
        self.reply_plain_is_error = false;
        self.reply_plain_is_raw = false;
        self.copied_index = None;
        self.copied_until = None;
        self.lang_panel = None;

        self.live_floor
    }

    fn retain_rows_from_floor(&mut self) {
        self.history_index.retain_from(self.live_floor);
        let mut next_rows = Vec::with_capacity(self.rows.len());
        let mut next_meta = Vec::with_capacity(self.row_meta.len());
        for (row, meta) in self.rows.drain(..).zip(self.row_meta.drain(..)) {
            if meta.0 >= self.live_floor {
                next_rows.push(row);
                next_meta.push(meta);
            }
        }
        self.rows = next_rows;
        self.row_meta = next_meta;
    }

    /// Requests a reply suggestion (used by keyboard `r`/`R`/Korean IME alias and global hotkey).
    ///
    /// Returns `Some(UiCommand::RequestReply)` unless a reply is already generating.
    pub fn trigger_reply_request(&self) -> Option<UiCommand> {
        if self.reply_generating {
            None
        } else {
            Some(UiCommand::RequestReply)
        }
    }

    /// Handles a keyboard event according to docs/tui-plan.md 3.5 and docs/session-plan.md U-6.
    ///
    /// Returns `(changed, action)` where `changed` indicates whether the screen needs redrawing.
    pub fn handle_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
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

        // On Windows, crossterm delivers KeyEventKind::Release as well as Press.
        if is_repeat_ok {
            if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                return (false, TuiAction::None);
            }
        } else if key.kind != KeyEventKind::Press {
            return (false, TuiAction::None);
        }

        // Ctrl+C -> Quit (always global, even in rename/explorer).
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C'))
        {
            return (false, TuiAction::Command(UiCommand::Quit));
        }

        // Inline rename input captures all keys until Enter / Esc (U-6).
        if self.rename_input.is_some() {
            return self.handle_rename_key(key);
        }

        // File explorer overlay captures all keys until file selected or Esc (U-9).
        if self.explorer.is_some() {
            return self.handle_explorer_key(key);
        }

        // F10 language panel captures all keys except Ctrl+C (U-L1, T-3).
        if self.lang_panel.is_some() {
            return self.handle_lang_panel_key(key);
        }

        // Settings tab (U-4, U-7): Ctrl+C already handled above; sub-views capture all keys,
        // and overview ignores unrelated shortcuts (F2..F10, q) while allowing Tab/Shift+Tab.
        if self.active_tab == ActiveTab::Settings {
            if self.settings_tab.captures_all_keys() {
                return self.handle_settings_key(key, now);
            }
            let no_ctrl_alt = !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            match key.code {
                KeyCode::BackTab if no_ctrl_alt => {
                    return (self.cycle_tab(false), TuiAction::None);
                }
                KeyCode::Tab if no_ctrl_alt => {
                    let forward = !key.modifiers.contains(KeyModifiers::SHIFT);
                    return (self.cycle_tab(forward), TuiAction::None);
                }
                _ => return self.handle_settings_key(key, now),
            }
        }

        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        // Global keys (U-6): Tab / Shift+Tab, F2, F3, F4, q/Q/Korean IME q-key alias.
        match key.code {
            KeyCode::BackTab if no_ctrl_alt => {
                return (self.cycle_tab(false), TuiAction::None);
            }
            KeyCode::Tab if no_ctrl_alt => {
                let forward = !key.modifiers.contains(KeyModifiers::SHIFT);
                return (self.cycle_tab(forward), TuiAction::None);
            }
            KeyCode::F(2) if no_ctrl_alt => {
                self.session_alert = None;
                self.lang_alert_active = false;
                self.pending_trash = None;
                return (false, TuiAction::Session(SessionCommand::ToggleRecording));
            }
            KeyCode::F(3) if no_ctrl_alt => {
                self.session_alert = None;
                self.lang_alert_active = false;
                return (false, TuiAction::Session(SessionCommand::CycleMode));
            }
            KeyCode::F(4) if no_ctrl_alt => {
                self.session_alert = None;
                self.lang_alert_active = false;
                self.pending_trash = None;
                let keep_from = self.clear_live();
                return (
                    true,
                    TuiAction::CommandAndSession(
                        UiCommand::ClearLive { keep_from },
                        SessionCommand::NewSession,
                    ),
                );
            }
            KeyCode::F(8) if no_ctrl_alt => {
                // L-8: F8 requests a summary, temporarily shows the notes pane for this run
                // (without saving notes_pane), re-engages notes follow, keeps focus unchanged,
                // and switches to Live from Sessions/Playback.
                self.pending_trash = None;
                let switched = self.active_tab != ActiveTab::Live;
                self.active_tab = ActiveTab::Live;
                let revealed = !self.should_show_notes_pane();
                self.notes_pane_temp_shown = true;
                let followed = self.notes_scroll_end();
                return (
                    switched || revealed || followed,
                    TuiAction::Command(UiCommand::RequestSummary),
                );
            }
            KeyCode::F(9) if no_ctrl_alt => {
                self.session_alert = None;
                self.lang_alert_active = false;
                return (false, TuiAction::Session(SessionCommand::CycleMic));
            }
            // hangul-ok-begin: Korean IME key alias for q (B-3)
            KeyCode::Char('q' | 'Q' | 'ㅂ') if no_ctrl_alt => {
                // hangul-ok-end
                return (false, TuiAction::Command(UiCommand::Quit));
            }
            _ => {}
        }

        match self.active_tab {
            ActiveTab::Live => self.handle_live_key(key, no_ctrl_alt, now),
            ActiveTab::Sessions => self.handle_sessions_key(key, no_ctrl_alt, now),
            ActiveTab::Player => self.handle_player_key(key, no_ctrl_alt),
            ActiveTab::Settings => self.handle_settings_key(key, now),
        }
    }

    fn current_caption_locale(&self) -> Option<CaptionLocale> {
        let current = match &self.language_status.caption {
            CaptionLocaleState::Set(loc) => Some(*loc),
            CaptionLocaleState::Applying { to }
            | CaptionLocaleState::NeedsRestart { to }
            | CaptionLocaleState::Failed { to, .. } => Some(*to),
            CaptionLocaleState::Unknown => None,
        };
        match current {
            Some(loc) if self.language_status.installed.contains(&loc) => Some(loc),
            Some(loc) if self.language_status.installed.is_empty() => Some(loc),
            _ => self.language_status.installed.first().copied(),
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        match &mut self.settings_tab.sub_view {
            SettingsSubView::KeyInput(input) => {
                let was_busy = input.is_busy();
                let (changed, action) = input.handle_key(key);
                match action {
                    KeyInputAction::None => (changed, TuiAction::None),
                    KeyInputAction::Submit(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, TuiAction::Settings(cmd))
                    }
                    KeyInputAction::Cancel => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        if !self.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        let act = if was_busy {
                            TuiAction::Settings(SettingsCommand::Cancel)
                        } else {
                            TuiAction::None
                        };
                        (true, act)
                    }
                }
            }
            SettingsSubView::LoadingModels { .. } => {
                if key.code == KeyCode::Esc {
                    self.settings_tab.sub_view = SettingsSubView::Overview;
                    if !self.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::LoadingDestinations => {
                if key.code == KeyCode::Esc {
                    self.settings_tab.sub_view = SettingsSubView::Overview;
                    if !self.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::DestinationPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    DestinationPickerAction::None => (changed, TuiAction::None),
                    DestinationPickerAction::Cancel => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    DestinationPickerAction::Select(export) => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::SetExport(export)),
                        )
                    }
                }
            }
            SettingsSubView::ReviewMenu(menu) => {
                let (changed, action) = menu.handle_key(key);
                match action {
                    ReviewMenuAction::None => (changed, TuiAction::None),
                    ReviewMenuAction::Cancel => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    ReviewMenuAction::CheckNow => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::Settings(SettingsCommand::CheckReviews))
                    }
                    ReviewMenuAction::SelectDatabase => {
                        self.settings_tab.sub_view = SettingsSubView::LoadingReviewDatabases {
                            enable_after_select: false,
                        };
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::ListReviewDatabases),
                        )
                    }
                    ReviewMenuAction::TurnOff => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::Settings(SettingsCommand::SetReview(false)))
                    }
                }
            }
            SettingsSubView::LoadingReviewDatabases { .. } => {
                if key.code == KeyCode::Esc {
                    self.settings_tab.sub_view = SettingsSubView::Overview;
                    if !self.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::ReviewDbPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    ReviewDbPickerAction::None => (changed, TuiAction::None),
                    ReviewDbPickerAction::Cancel => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    ReviewDbPickerAction::Select {
                        id,
                        title,
                        enable_after_select,
                    } => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        self.settings_tab.pending_enable_review = enable_after_select;
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::SetReviewDatabase { id, title }),
                        )
                    }
                }
            }
            SettingsSubView::ModelPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    ModelPickerAction::None => (changed, TuiAction::None),
                    ModelPickerAction::Send(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, TuiAction::Settings(cmd))
                    }
                    ModelPickerAction::Cancel => {
                        self.settings_tab.sub_view = SettingsSubView::Overview;
                        if !self.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        (true, TuiAction::Settings(SettingsCommand::Cancel))
                    }
                }
            }
            SettingsSubView::LangEdit {
                row,
                selected_caption,
                original_caption,
                selected_target,
                original_target,
            } => match key.code {
                KeyCode::Esc => {
                    self.settings_tab.sub_view = SettingsSubView::Overview;
                    (true, TuiAction::None)
                }
                KeyCode::Left if no_ctrl_alt => match *row {
                    LangPanelRow::Caption => {
                        let installed = &self.language_status.installed;
                        if installed.len() <= 1 {
                            return (false, TuiAction::None);
                        }
                        let cur = selected_caption
                            .and_then(|loc| installed.iter().position(|&c| c == loc))
                            .unwrap_or(0);
                        let next = (cur + installed.len() - 1) % installed.len();
                        let next_loc = installed[next];
                        let changed = *selected_caption != Some(next_loc);
                        *selected_caption = Some(next_loc);
                        (changed, TuiAction::None)
                    }
                    LangPanelRow::Target => {
                        let cur = Lang::ALL
                            .iter()
                            .position(|&l| l == *selected_target)
                            .unwrap_or(0);
                        let next = (cur + Lang::ALL.len() - 1) % Lang::ALL.len();
                        let next_lang = Lang::ALL[next];
                        let changed = *selected_target != next_lang;
                        *selected_target = next_lang;
                        (changed, TuiAction::None)
                    }
                },
                KeyCode::Right if no_ctrl_alt => match *row {
                    LangPanelRow::Caption => {
                        let installed = &self.language_status.installed;
                        if installed.len() <= 1 {
                            return (false, TuiAction::None);
                        }
                        let cur = selected_caption
                            .and_then(|loc| installed.iter().position(|&c| c == loc))
                            .unwrap_or(0);
                        let next = (cur + 1) % installed.len();
                        let next_loc = installed[next];
                        let changed = *selected_caption != Some(next_loc);
                        *selected_caption = Some(next_loc);
                        (changed, TuiAction::None)
                    }
                    LangPanelRow::Target => {
                        let cur = Lang::ALL
                            .iter()
                            .position(|&l| l == *selected_target)
                            .unwrap_or(0);
                        let next = (cur + 1) % Lang::ALL.len();
                        let next_lang = Lang::ALL[next];
                        let changed = *selected_target != next_lang;
                        *selected_target = next_lang;
                        (changed, TuiAction::None)
                    }
                },
                KeyCode::Enter if no_ctrl_alt => {
                    let action = match *row {
                        LangPanelRow::Caption => match *selected_caption {
                            Some(loc) if *original_caption != Some(loc) => {
                                TuiAction::Session(SessionCommand::SetCaptionLocale(loc))
                            }
                            _ => TuiAction::None,
                        },
                        LangPanelRow::Target => {
                            if *selected_target != *original_target {
                                TuiAction::Session(SessionCommand::SetTarget(*selected_target))
                            } else {
                                TuiAction::None
                            }
                        }
                    };
                    self.settings_tab.sub_view = SettingsSubView::Overview;
                    (true, action)
                }
                _ => (false, TuiAction::None),
            },
            SettingsSubView::Overview => {
                if !no_ctrl_alt {
                    return (false, TuiAction::None);
                }
                match key.code {
                    KeyCode::Up => {
                        let next = self.settings_tab.selected_row.step(-1);
                        let cleared = self.settings_tab.pending_key_remove.take().is_some();
                        let moved = next != self.settings_tab.selected_row;
                        self.settings_tab.selected_row = next;
                        if moved {
                            self.settings_tab.alert = None;
                        }
                        (moved || cleared, TuiAction::None)
                    }
                    KeyCode::Down => {
                        let next = self.settings_tab.selected_row.step(1);
                        let cleared = self.settings_tab.pending_key_remove.take().is_some();
                        let moved = next != self.settings_tab.selected_row;
                        self.settings_tab.selected_row = next;
                        if moved {
                            self.settings_tab.alert = None;
                        }
                        (moved || cleared, TuiAction::None)
                    }
                    KeyCode::Esc => {
                        let c1 = self.settings_tab.pending_key_remove.take().is_some();
                        let c2 = self.settings_tab.alert.take().is_some();
                        (c1 || c2, TuiAction::None)
                    }
                    KeyCode::Delete => {
                        let has_key = self.settings_status.key.is_some();
                        let (changed, cmd) = self.settings_tab.press_delete_key(has_key, now);
                        match cmd {
                            Some(c) => (changed, TuiAction::Settings(c)),
                            None => (changed, TuiAction::None),
                        }
                    }
                    KeyCode::Left | KeyCode::Right
                        if matches!(
                            self.settings_tab.selected_row,
                            SettingsRow::CaptionLocale | SettingsRow::TargetLang
                        ) =>
                    {
                        let forward = key.code == KeyCode::Right;
                        match self.settings_tab.selected_row {
                            SettingsRow::CaptionLocale => {
                                let installed = &self.language_status.installed;
                                if installed.len() <= 1 {
                                    return (false, TuiAction::None);
                                }
                                let cur = self
                                    .current_caption_locale()
                                    .and_then(|loc| installed.iter().position(|&c| c == loc))
                                    .unwrap_or(0);
                                let next = if forward {
                                    (cur + 1) % installed.len()
                                } else {
                                    (cur + installed.len() - 1) % installed.len()
                                };
                                (
                                    true,
                                    TuiAction::Session(SessionCommand::SetCaptionLocale(
                                        installed[next],
                                    )),
                                )
                            }
                            SettingsRow::TargetLang => {
                                let cur = Lang::ALL
                                    .iter()
                                    .position(|&l| l == self.language_status.target)
                                    .unwrap_or(0);
                                let next = if forward {
                                    (cur + 1) % Lang::ALL.len()
                                } else {
                                    (cur + Lang::ALL.len() - 1) % Lang::ALL.len()
                                };
                                (
                                    true,
                                    TuiAction::Session(SessionCommand::SetTarget(Lang::ALL[next])),
                                )
                            }
                            _ => (false, TuiAction::None),
                        }
                    }
                    KeyCode::Enter => {
                        self.settings_tab.pending_key_remove = None;
                        self.settings_tab.alert = None;
                        match self.settings_tab.selected_row {
                            SettingsRow::Provider | SettingsRow::Key => {
                                self.settings_tab.sub_view =
                                    SettingsSubView::KeyInput(KeyInputState::new());
                                (true, TuiAction::None)
                            }
                            SettingsRow::TranslateModel
                            | SettingsRow::ReplyModel
                            | SettingsRow::NotesModel => {
                                if self.settings_status.key.is_none() {
                                    self.settings_tab.alert = Some(AlertLine {
                                        text: "Set an API key first.".to_string(),
                                        is_error: false,
                                        is_raw: false,
                                    });
                                    return (true, TuiAction::None);
                                }
                                let purpose = match self.settings_tab.selected_row {
                                    SettingsRow::TranslateModel => ModelPurpose::Translate,
                                    SettingsRow::ReplyModel => ModelPurpose::Reply,
                                    _ => ModelPurpose::Notes,
                                };
                                self.settings_tab.sub_view =
                                    SettingsSubView::LoadingModels { purpose };
                                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                (true, TuiAction::Settings(SettingsCommand::Refresh))
                            }
                            SettingsRow::CaptionLocale => {
                                let cur = self.current_caption_locale();
                                self.settings_tab.sub_view = SettingsSubView::LangEdit {
                                    row: LangPanelRow::Caption,
                                    selected_caption: cur,
                                    original_caption: cur,
                                    selected_target: self.language_status.target,
                                    original_target: self.language_status.target,
                                };
                                (true, TuiAction::None)
                            }
                            SettingsRow::TargetLang => {
                                let cur = self.current_caption_locale();
                                self.settings_tab.sub_view = SettingsSubView::LangEdit {
                                    row: LangPanelRow::Target,
                                    selected_caption: cur,
                                    original_caption: cur,
                                    selected_target: self.language_status.target,
                                    original_target: self.language_status.target,
                                };
                                (true, TuiAction::None)
                            }
                            SettingsRow::NotesEnabled => {
                                let next = !self.settings_status.notes_enabled;
                                (
                                    true,
                                    TuiAction::Settings(SettingsCommand::SetNotesEnabled(next)),
                                )
                            }
                            SettingsRow::NotesExport => {
                                self.settings_tab.sub_view = SettingsSubView::LoadingDestinations;
                                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                (true, TuiAction::Settings(SettingsCommand::ListDestinations))
                            }
                            SettingsRow::NotesReview => {
                                if self.settings_status.notes_review {
                                    let menu = ReviewMenuState::for_export(
                                        &self.settings_status.notes_export,
                                    );
                                    self.settings_tab.sub_view = SettingsSubView::ReviewMenu(menu);
                                    (true, TuiAction::None)
                                } else {
                                    let needs_notion_db = matches!(
                                        &self.settings_status.notes_export,
                                        NotesExport::Notion { review_db, .. }
                                            if review_db
                                                .as_deref()
                                                .map(str::trim)
                                                .is_none_or(str::is_empty)
                                    );
                                    if needs_notion_db {
                                        self.settings_tab.sub_view =
                                            SettingsSubView::LoadingReviewDatabases {
                                                enable_after_select: true,
                                            };
                                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                        (
                                            true,
                                            TuiAction::Settings(
                                                SettingsCommand::ListReviewDatabases,
                                            ),
                                        )
                                    } else {
                                        (
                                            true,
                                            TuiAction::Settings(SettingsCommand::SetReview(true)),
                                        )
                                    }
                                }
                            }
                        }
                    }
                    _ => (false, TuiAction::None),
                }
            }
        }
    }

    fn handle_rename_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.rename_input = None;
                (true, TuiAction::None)
            }
            KeyCode::Enter => {
                if let Some(rename) = self.rename_input.take() {
                    let trimmed = rename.buffer.trim().to_string();
                    if !trimmed.is_empty() {
                        self.session_alert = None;
                        return (
                            true,
                            TuiAction::Session(SessionCommand::Rename {
                                id: rename.id,
                                name: trimmed,
                            }),
                        );
                    }
                }
                (true, TuiAction::None)
            }
            KeyCode::Backspace => {
                if let Some(ref mut rename) = self.rename_input {
                    let popped = rename.buffer.pop().is_some();
                    return (popped, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Char(ch) if no_ctrl_alt && !ch.is_control() => {
                if let Some(ref mut rename) = self.rename_input {
                    rename.buffer.push(ch);
                    return (true, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn handle_explorer_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let Some(ref mut exp) = self.explorer else {
            return (false, TuiAction::None);
        };
        let (changed, action) = exp.handle_key(key);
        match action {
            ExplorerAction::None => (changed, TuiAction::None),
            ExplorerAction::Closed => {
                self.explorer = None;
                (true, TuiAction::None)
            }
            ExplorerAction::Selected(path) => {
                if let Some(parent) = path.parent() {
                    self.last_open_dir = Some(parent.to_path_buf());
                }
                self.explorer = None;
                self.session_alert = None;
                (true, TuiAction::Session(SessionCommand::OpenFile(path)))
            }
        }
    }

    fn open_lang_panel(&mut self) {
        // Opening the language panel closes the reply dock if it is open (U-L1, T-1).
        self.reply_open = false;
        self.copied_index = None;
        self.copied_until = None;

        let current_caption = match &self.language_status.caption {
            CaptionLocaleState::Set(loc) => Some(*loc),
            CaptionLocaleState::Applying { to }
            | CaptionLocaleState::NeedsRestart { to }
            | CaptionLocaleState::Failed { to, .. } => Some(*to),
            CaptionLocaleState::Unknown => None,
        };
        let selected_caption = match current_caption {
            Some(loc) if self.language_status.installed.contains(&loc) => Some(loc),
            Some(loc) if self.language_status.installed.is_empty() => Some(loc),
            _ => self.language_status.installed.first().copied(),
        };
        let original_caption = current_caption.or(selected_caption);

        self.lang_panel = Some(LangPanelState {
            selected_row: LangPanelRow::Caption,
            selected_caption,
            original_caption,
            selected_target: self.language_status.target,
            original_target: self.language_status.target,
        });
    }

    fn cycle_lang_panel_value(&mut self, forward: bool) -> bool {
        let Some(ref mut panel) = self.lang_panel else {
            return false;
        };
        match panel.selected_row {
            LangPanelRow::Caption => {
                let installed = &self.language_status.installed;
                if installed.len() <= 1 {
                    return false;
                }
                let cur = panel
                    .selected_caption
                    .and_then(|loc| installed.iter().position(|&c| c == loc))
                    .unwrap_or(0);
                let next = if forward {
                    (cur + 1) % installed.len()
                } else {
                    (cur + installed.len() - 1) % installed.len()
                };
                let next_loc = installed[next];
                let changed = panel.selected_caption != Some(next_loc);
                panel.selected_caption = Some(next_loc);
                changed
            }
            LangPanelRow::Target => {
                let cur = Lang::ALL
                    .iter()
                    .position(|&l| l == panel.selected_target)
                    .unwrap_or(0);
                let len = Lang::ALL.len();
                let next = if forward {
                    (cur + 1) % len
                } else {
                    (cur + len - 1) % len
                };
                let next_lang = Lang::ALL[next];
                let changed = panel.selected_target != next_lang;
                panel.selected_target = next_lang;
                changed
            }
        }
    }

    fn handle_lang_panel_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.lang_panel = None;
                (true, TuiAction::None)
            }
            KeyCode::Up if no_ctrl_alt => {
                if let Some(ref mut panel) = self.lang_panel {
                    let changed = panel.selected_row != LangPanelRow::Caption;
                    panel.selected_row = LangPanelRow::Caption;
                    return (changed, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Down if no_ctrl_alt => {
                if let Some(ref mut panel) = self.lang_panel {
                    let changed = panel.selected_row != LangPanelRow::Target;
                    panel.selected_row = LangPanelRow::Target;
                    return (changed, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Left if no_ctrl_alt => (self.cycle_lang_panel_value(false), TuiAction::None),
            KeyCode::Right if no_ctrl_alt => (self.cycle_lang_panel_value(true), TuiAction::None),
            KeyCode::Enter if no_ctrl_alt => {
                let Some(panel) = self.lang_panel.take() else {
                    return (false, TuiAction::None);
                };
                let mut cmds = Vec::new();
                if let Some(loc) = panel.selected_caption {
                    if panel.original_caption != Some(loc) {
                        cmds.push(SessionCommand::SetCaptionLocale(loc));
                    }
                }
                if panel.selected_target != panel.original_target {
                    cmds.push(SessionCommand::SetTarget(panel.selected_target));
                }
                if !cmds.is_empty() {
                    self.session_alert = None;
                    self.lang_alert_active = false;
                }
                let action = match cmds.len() {
                    0 => TuiAction::None,
                    1 => TuiAction::Session(cmds.remove(0)),
                    _ => TuiAction::Sessions(cmds),
                };
                (true, action)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn handle_live_key(
        &mut self,
        key: KeyEvent,
        no_ctrl_alt: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        // hangul-ok-begin: Korean IME key aliases for Ctrl+L and r (B-3)
        if ctrl_only && matches!(key.code, KeyCode::Char('l' | 'L' | 'ㅣ')) {
            let keep_from = self.clear_live();
            return (true, TuiAction::Command(UiCommand::ClearLive { keep_from }));
        }

        match key.code {
            KeyCode::F(10) if no_ctrl_alt => {
                self.open_lang_panel();
                (true, TuiAction::None)
            }
            KeyCode::Enter | KeyCode::Char(' ' | 'r' | 'R' | 'ㄱ') if no_ctrl_alt => {
                // hangul-ok-end
                if let Some(cmd) = self.trigger_reply_request() {
                    (false, TuiAction::Command(cmd))
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Char(c @ ('1' | '2' | '3')) if no_ctrl_alt => {
                if self.is_reply_open() {
                    let idx = usize::from((c as u8) - b'1');
                    if let Some((en, _)) = self.reply_options.get(idx) {
                        self.copied_index = Some(idx);
                        self.copied_until = Some(now + COPY_FEEDBACK_DURATION);
                        return (true, TuiAction::CopyToClipboard(en.clone()));
                    }
                }
                (false, TuiAction::None)
            }
            // hangul-ok-begin: Korean IME key alias for n (liveui-plan L-6)
            KeyCode::Char('n' | 'N' | 'ㅜ') if no_ctrl_alt => {
                // hangul-ok-end
                (self.toggle_notes_pane(), TuiAction::None)
            }
            KeyCode::Left if no_ctrl_alt && !self.is_reply_open() => {
                (self.set_live_focus(LiveFocus::Translation), TuiAction::None)
            }
            KeyCode::Right if no_ctrl_alt && !self.is_reply_open() => {
                (self.set_live_focus(LiveFocus::Notes), TuiAction::None)
            }
            KeyCode::Esc => {
                if self.is_reply_open() {
                    self.reply_open = false;
                    self.copied_index = None;
                    self.copied_until = None;
                    (true, TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Up => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_up(1), TuiAction::None)
                } else {
                    (self.scroll_up(1), TuiAction::None)
                }
            }
            KeyCode::PageUp => {
                if self.live_focus() == LiveFocus::Notes {
                    let page = self.notes_viewport_height.saturating_sub(1).max(1);
                    (self.notes_scroll_up(page), TuiAction::None)
                } else {
                    let page = self.last_viewport_height.saturating_sub(1).max(1);
                    (self.scroll_up(page), TuiAction::None)
                }
            }
            KeyCode::Down => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_down(1), TuiAction::None)
                } else {
                    (self.scroll_down(1), TuiAction::None)
                }
            }
            KeyCode::PageDown => {
                if self.live_focus() == LiveFocus::Notes {
                    let page = self.notes_viewport_height.saturating_sub(1).max(1);
                    (self.notes_scroll_down(page), TuiAction::None)
                } else {
                    let page = self.last_viewport_height.saturating_sub(1).max(1);
                    (self.scroll_down(page), TuiAction::None)
                }
            }
            KeyCode::Home if no_ctrl_alt => {
                // L-7: Home scrolls to top only when the notes pane is focused.
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_home(), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::End => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_end(), TuiAction::None)
                } else {
                    let max_scroll = self
                        .last_total_lines
                        .saturating_sub(self.last_viewport_height);
                    let changed = !self.follow || self.scroll_top != max_scroll;
                    self.follow = true;
                    self.scroll_top = max_scroll;
                    (changed, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }

    fn handle_sessions_key(
        &mut self,
        key: KeyEvent,
        no_ctrl_alt: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        if !no_ctrl_alt {
            return (false, TuiAction::None);
        }

        match key.code {
            KeyCode::F(7) => {
                self.pending_trash = None;
                self.session_alert = None;
                let ext_refs: Vec<&str> = self
                    .supported_extensions
                    .iter()
                    .map(String::as_str)
                    .collect();
                self.explorer = Some(AudioFileExplorer::open(
                    self.last_open_dir.as_deref(),
                    &ext_refs,
                ));
                (true, TuiAction::None)
            }
            KeyCode::Esc => {
                if self.pending_trash.take().is_some() {
                    (true, TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Up => (self.move_session_selection(-1), TuiAction::None),
            KeyCode::Down => (self.move_session_selection(1), TuiAction::None),
            KeyCode::PageUp => {
                let page = self.session_viewport_height.saturating_sub(1).max(1) as isize;
                (self.move_session_selection(-page), TuiAction::None)
            }
            KeyCode::PageDown => {
                let page = self.session_viewport_height.saturating_sub(1).max(1) as isize;
                (self.move_session_selection(page), TuiAction::None)
            }
            KeyCode::Home => (self.select_session_index(0), TuiAction::None),
            KeyCode::End => {
                let last = self.sessions.len().saturating_sub(1);
                (self.select_session_index(last), TuiAction::None)
            }
            KeyCode::Enter => {
                let Some(session) = self.sessions.get(self.session_selected) else {
                    return (false, TuiAction::None);
                };
                self.pending_trash = None;
                self.session_alert = None;
                (
                    false,
                    TuiAction::Session(SessionCommand::OpenSession(session.id.clone())),
                )
            }
            KeyCode::F(5) => {
                let Some(session) = self.sessions.get(self.session_selected) else {
                    return (false, TuiAction::None);
                };
                self.pending_trash = None;
                self.session_alert = None;
                (
                    false,
                    TuiAction::Session(SessionCommand::ContinueSession(session.id.clone())),
                )
            }
            KeyCode::F(6) => {
                let Some(session) = self.sessions.get(self.session_selected) else {
                    return (false, TuiAction::None);
                };
                self.pending_trash = None;
                self.rename_input = Some(RenameInput {
                    id: session.id.clone(),
                    buffer: session.name.clone(),
                });
                (true, TuiAction::None)
            }
            KeyCode::Delete => {
                let Some(session) = self.sessions.get(self.session_selected) else {
                    return (false, TuiAction::None);
                };
                let target_id = session.id.clone();
                let confirmed = self
                    .pending_trash
                    .as_ref()
                    .is_some_and(|p| p.id == target_id && now < p.expires_at);
                if confirmed {
                    self.pending_trash = None;
                    self.session_alert = None;
                    (true, TuiAction::Session(SessionCommand::Trash(target_id)))
                } else {
                    self.pending_trash = Some(PendingTrash {
                        id: target_id,
                        expires_at: now + TRASH_CONFIRM_DURATION,
                    });
                    (true, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }

    fn handle_player_key(&mut self, key: KeyEvent, no_ctrl_alt: bool) -> (bool, TuiAction) {
        if !no_ctrl_alt {
            return (false, TuiAction::None);
        }

        match key.code {
            KeyCode::Char(' ') => {
                self.session_alert = None;
                (false, TuiAction::Session(SessionCommand::PlayPause))
            }
            KeyCode::Left => {
                let delta = if key.modifiers.contains(KeyModifiers::SHIFT) {
                    -PLAYER_SEEK_BIG_STEP_MS
                } else {
                    -PLAYER_SEEK_STEP_MS
                };
                (false, TuiAction::Session(SessionCommand::SeekBy(delta)))
            }
            KeyCode::Right => {
                let delta = if key.modifiers.contains(KeyModifiers::SHIFT) {
                    PLAYER_SEEK_BIG_STEP_MS
                } else {
                    PLAYER_SEEK_STEP_MS
                };
                (false, TuiAction::Session(SessionCommand::SeekBy(delta)))
            }
            KeyCode::Up => {
                if self.player_transcript.is_empty() {
                    return (false, TuiAction::None);
                }
                let prev_follow = self.player_follow;
                let prev_sel = self.player_selected;
                if self.player_follow {
                    if let PlayerStatus::Open {
                        current_line: Some(cur),
                        ..
                    } = &self.player_status
                    {
                        self.player_selected = (*cur).min(self.player_transcript.len() - 1);
                    }
                    self.player_follow = false;
                }
                self.player_selected = self.player_selected.saturating_sub(1);
                (
                    self.player_follow != prev_follow || self.player_selected != prev_sel,
                    TuiAction::None,
                )
            }
            KeyCode::Down => {
                if self.player_transcript.is_empty() {
                    return (false, TuiAction::None);
                }
                let prev_follow = self.player_follow;
                let prev_sel = self.player_selected;
                let last = self.player_transcript.len() - 1;
                if self.player_follow {
                    if let PlayerStatus::Open {
                        current_line: Some(cur),
                        ..
                    } = &self.player_status
                    {
                        self.player_selected = (*cur).min(last);
                    }
                    self.player_follow = false;
                }
                self.player_selected = self.player_selected.saturating_add(1).min(last);
                (
                    self.player_follow != prev_follow || self.player_selected != prev_sel,
                    TuiAction::None,
                )
            }
            KeyCode::Enter => {
                if self.player_selected < self.player_transcript.len() {
                    (
                        false,
                        TuiAction::Session(SessionCommand::SeekToLine(self.player_selected)),
                    )
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::End => {
                let prev_follow = self.player_follow;
                let prev_sel = self.player_selected;
                self.player_follow = true;
                if let PlayerStatus::Open {
                    current_line: Some(cur),
                    ..
                } = &self.player_status
                {
                    if !self.player_transcript.is_empty() {
                        self.player_selected = (*cur).min(self.player_transcript.len() - 1);
                    }
                }
                (
                    self.player_follow != prev_follow || self.player_selected != prev_sel,
                    TuiAction::None,
                )
            }
            KeyCode::Esc => {
                self.session_alert = None;
                (false, TuiAction::Session(SessionCommand::ClosePlayer))
            }
            _ => (false, TuiAction::None),
        }
    }

    fn move_session_selection(&mut self, delta: isize) -> bool {
        if self.sessions.is_empty() {
            return false;
        }
        let max_idx = self.sessions.len() - 1;
        let next = if delta >= 0 {
            self.session_selected
                .saturating_add(delta as usize)
                .min(max_idx)
        } else {
            self.session_selected.saturating_sub(delta.unsigned_abs())
        };
        self.select_session_index(next)
    }

    fn select_session_index(&mut self, target: usize) -> bool {
        if self.sessions.is_empty() {
            return false;
        }
        let clamped = target.min(self.sessions.len() - 1);
        let cleared_trash = self.pending_trash.take().is_some();
        let moved = clamped != self.session_selected;
        self.session_selected = clamped;
        moved || cleared_trash
    }

    /// Splits mutable borrows for the active file explorer and the frame hit map.
    pub(crate) fn explorer_and_hit_map_mut(
        &mut self,
    ) -> (Option<&mut AudioFileExplorer>, &mut HitMap) {
        (self.explorer.as_mut(), &mut self.hit_map)
    }

    /// Selects Sessions row `idx` if in bounds, clearing any pending trash confirmation.
    pub(crate) fn select_session_row(&mut self, idx: usize) -> bool {
        if idx >= self.sessions.len() {
            return false;
        }
        self.select_session_index(idx)
    }

    /// Selects Playback transcript line `idx` if in bounds and disengages auto-follow.
    pub(crate) fn select_player_line(&mut self, idx: usize) -> bool {
        if idx >= self.player_transcript.len() {
            return false;
        }
        let prev_follow = self.player_follow;
        let prev_sel = self.player_selected;
        self.player_follow = false;
        self.player_selected = idx;
        prev_follow != self.player_follow || prev_sel != self.player_selected
    }

    /// Scrolls the notes pane to the very top and disengages auto-follow when scrollable.
    pub fn notes_scroll_home(&mut self) -> bool {
        let max_scroll = self
            .notes_total_lines
            .saturating_sub(self.notes_viewport_height);
        let prev_top = if self.notes_follow {
            max_scroll
        } else {
            self.notes_scroll_top.min(max_scroll)
        };
        let next_follow = max_scroll == 0;
        let changed = prev_top != 0 || self.notes_follow != next_follow;
        self.notes_scroll_top = 0;
        self.notes_follow = next_follow;
        changed
    }

    /// Scrolls the notes pane to the bottom and re-engages auto-follow.
    pub fn notes_scroll_end(&mut self) -> bool {
        let max_scroll = self
            .notes_total_lines
            .saturating_sub(self.notes_viewport_height);
        let changed = !self.notes_follow || self.notes_scroll_top != max_scroll;
        self.notes_follow = true;
        self.notes_scroll_top = max_scroll;
        changed
    }

    /// Scrolls the notes pane upward by `delta` rows, disengaging auto-follow if moved above bottom.
    pub fn notes_scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .notes_total_lines
            .saturating_sub(self.notes_viewport_height);
        let prev_top = if self.notes_follow {
            max_scroll
        } else {
            self.notes_scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.notes_follow;
        self.notes_scroll_top = next_top;
        if next_top < max_scroll {
            self.notes_follow = false;
        }
        next_top != prev_top || self.notes_follow != was_follow
    }

    /// Scrolls the notes pane downward by `delta` rows, re-engaging auto-follow at bottom.
    pub fn notes_scroll_down(&mut self, delta: usize) -> bool {
        if self.notes_follow {
            return false;
        }
        let max_scroll = self
            .notes_total_lines
            .saturating_sub(self.notes_viewport_height);
        let prev_top = self.notes_scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.notes_scroll_top = next_top;
        if next_top >= max_scroll {
            self.notes_follow = true;
        }
        next_top != prev_top || self.notes_follow
    }

    pub(crate) fn scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .last_total_lines
            .saturating_sub(self.last_viewport_height);
        let prev_top = if self.follow {
            max_scroll
        } else {
            self.scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.follow;
        self.scroll_top = next_top;
        if next_top < max_scroll {
            self.follow = false;
        }
        next_top != prev_top || self.follow != was_follow
    }

    pub(crate) fn scroll_down(&mut self, delta: usize) -> bool {
        if self.follow {
            return false;
        }
        let max_scroll = self
            .last_total_lines
            .saturating_sub(self.last_viewport_height);
        let prev_top = self.scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.scroll_top = next_top;
        if next_top >= max_scroll {
            self.follow = true;
        }
        next_top != prev_top || self.follow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{
        EntryState, LogEntry, ReplyOutput, ReplyPair, ReplySet, SourceStatus, Timestamp, Usage,
    };
    use rtt_uicommon::history::MAX_HISTORY_ENTRIES;

    fn entry(id: u64, src: &str, ko: Option<&str>, state: EntryState) -> LogEntry {
        LogEntry {
            id: SentenceId(id),
            at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
            source: src.to_string(),
            translation: ko.map(str::to_string),
            state,
            speaker: None,
            lang: None,
        }
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn sample_reply_output() -> ReplyOutput {
        ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_text: "Target?".to_string(),
                target_gloss: Some("대상?".to_string()),
                replies: vec![
                    ReplyPair {
                        text: "First reply.".to_string(),
                        gloss: Some("첫 번째 답변.".to_string()),
                    },
                    ReplyPair {
                        text: "Second reply.".to_string(),
                        gloss: Some("두 번째 답변.".to_string()),
                    },
                    ReplyPair {
                        text: "Third reply.".to_string(),
                        gloss: Some("세 번째 답변.".to_string()),
                    },
                ],
            }),
            usage: Usage::default(),
        }
    }

    #[test]
    fn applies_all_six_ui_update_variants_and_alert_priority() {
        let mut st = TuiState::new(UtcOffset::UTC);

        // 1. HistoryLoaded
        st.apply_update(UiUpdate::HistoryLoaded(vec![entry(
            1,
            "One.",
            Some("하나."),
            EntryState::Done,
        )]));
        assert_eq!(st.rows().len(), 1);
        assert_eq!(st.rows()[0].translation, "하나.");

        // 2. EntryUpsert (append + replace in place)
        st.apply_update(UiUpdate::EntryUpsert(entry(
            2,
            "Two",
            None,
            EntryState::Open,
        )));
        assert_eq!(st.rows().len(), 2);
        st.apply_update(UiUpdate::EntryUpsert(entry(
            2,
            "Two.",
            Some("둘."),
            EntryState::Done,
        )));
        assert_eq!(st.rows().len(), 2);
        assert_eq!(st.rows()[1].translation, "둘.");

        // 3. Stats
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.123,
            partial_translation_on: false,
            ..StatsSnapshot::default()
        }));
        assert_eq!(st.cost_text(), "Today $0.12");
        assert_eq!(
            st.active_alert().expect("status fallback").text,
            "Partial translation off"
        );

        // 4. Notice beats status fallback
        st.apply_update(UiUpdate::Notice("Settings warning".to_string()));
        assert_eq!(st.active_alert().expect("notice").text, "Settings warning");

        // 5. Source warning beats notice; Source error beats reply error
        st.apply_update(UiUpdate::Source(SourceStatus::Starting));
        assert_eq!(
            st.active_alert().expect("source starting").text,
            "Connecting to Live Captions…"
        );
        assert!(!st.active_alert().expect("not error").is_error);

        // 6. Reply failed beats source warning
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "No recent captions.".to_string(),
        }));
        let reply_err = st.active_alert().expect("reply err");
        assert_eq!(reply_err.text, "Error: No recent captions.");
        assert!(reply_err.is_error);

        // Source Unavailable beats reply error
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "missing".to_string(),
        }));
        let src_err = st.active_alert().expect("src err");
        assert!(src_err.text.contains("Live Captions unavailable"));
        assert!(src_err.is_error);
    }

    #[test]
    fn handles_all_3_5_keys_including_korean_and_release_filtering() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let now = Instant::now();

        // Release events are ignored on Windows
        let mut rel = press(KeyCode::Char('q'));
        rel.kind = KeyEventKind::Release;
        assert_eq!(st.handle_key(rel, now), (false, TuiAction::None));

        // Enter / Space / r / R / ㄱ -> RequestReply
        for code in [
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char('r'),
            KeyCode::Char('R'),
            KeyCode::Char('ㄱ'),
        ] {
            assert_eq!(
                st.handle_key(press(code), now),
                (false, TuiAction::Command(UiCommand::RequestReply))
            );
        }

        // Ctrl/Alt + Enter or Space are ignored
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL), now),
            (false, TuiAction::None)
        );
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::ALT), now),
            (false, TuiAction::None)
        );

        // Generating ignores Enter / Space / r / Esc
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        for code in [
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char('r'),
            KeyCode::Esc,
        ] {
            assert_eq!(st.handle_key(press(code), now), (false, TuiAction::None));
        }

        // Structured replies: 1-3 copy + 1s timer expiry + Esc dismiss
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
        assert!(st.is_reply_open());

        assert_eq!(
            st.handle_key(press(KeyCode::Char('2')), now),
            (
                true,
                TuiAction::CopyToClipboard("Second reply.".to_string())
            )
        );
        assert_eq!(st.copied_index(), Some(1));
        assert!(!st.tick(now + Duration::from_millis(500)));
        assert_eq!(st.copied_index(), Some(1));
        assert!(st.tick(now + Duration::from_secs(1)));
        assert_eq!(st.copied_index(), None);

        // Esc closes replies
        assert_eq!(
            st.handle_key(press(KeyCode::Esc), now),
            (true, TuiAction::None)
        );
        assert!(!st.is_reply_open());

        // 1-3 ignored when replies closed
        assert_eq!(
            st.handle_key(press(KeyCode::Char('1')), now),
            (false, TuiAction::None)
        );

        // q / Q / ㅂ / Ctrl+C -> Quit
        for ch in ['q', 'Q', 'ㅂ'] {
            assert_eq!(
                st.handle_key(press(KeyCode::Char(ch)), now),
                (false, TuiAction::Command(UiCommand::Quit))
            );
        }
        assert_eq!(
            st.handle_key(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                now
            ),
            (false, TuiAction::Command(UiCommand::Quit))
        );
    }

    #[test]
    fn follow_mode_pauses_on_scroll_up_stays_stationary_on_new_entries_and_resumes_on_end() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let now = Instant::now();

        // Simulate 50 virtual lines in a 10-row viewport -> max_scroll = 40.
        assert_eq!(st.sync_scroll_metrics(50, 10), 40);
        assert!(st.is_following());

        // Up arrow moves to 39 and disables follow.
        assert_eq!(
            st.handle_key(press(KeyCode::Up), now),
            (true, TuiAction::None)
        );
        assert!(!st.is_following());
        assert_eq!(st.scroll_top(), 39);

        // PageUp moves up by viewport_height - 1 = 9 -> 30.
        assert_eq!(
            st.handle_key(press(KeyCode::PageUp), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.scroll_top(), 30);

        // New entries increase total_lines to 60; scroll_top MUST stay at 30!
        assert_eq!(st.sync_scroll_metrics(60, 10), 30);
        assert!(!st.is_following());

        // Down / PageDown advance downward; reaching bottom re-enables follow.
        assert_eq!(
            st.handle_key(press(KeyCode::Down), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.scroll_top(), 31);

        assert_eq!(
            st.handle_key(press(KeyCode::PageDown), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.scroll_top(), 40);

        // End jumps to bottom (50) and re-enables follow.
        assert_eq!(
            st.handle_key(press(KeyCode::End), now),
            (true, TuiAction::None)
        );
        assert!(st.is_following());
        assert_eq!(st.scroll_top(), 50);
    }

    #[test]
    fn enforces_history_2000_entry_cap_via_history_index() {
        let mut st = TuiState::new(UtcOffset::UTC);
        for id in 1..=(MAX_HISTORY_ENTRIES as u64) {
            st.apply_update(UiUpdate::EntryUpsert(entry(
                id,
                &format!("Line {id}"),
                Some(&format!("줄 {id}")),
                EntryState::Done,
            )));
        }
        assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES);

        // 2,001st entry evicts oldest 500 -> 1,501 entries remaining.
        st.apply_update(UiUpdate::EntryUpsert(entry(
            (MAX_HISTORY_ENTRIES as u64) + 1,
            "Line 2001",
            Some("줄 2001"),
            EntryState::Done,
        )));
        assert_eq!(st.rows().len(), 1_501);
        assert_eq!(st.rows()[0].source, "Line 501");
        assert_eq!(st.rows()[1_500].source, "Line 2001");
    }

    #[test]
    fn spinner_tick_only_dirties_during_generating_and_is_idle_otherwise() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let far_future = Instant::now() + Duration::from_secs(60);

        // (b) Idle: no spinner timer, tick never dirties.
        assert_eq!(st.next_timer_deadline(), None);
        assert!(!st.tick(far_future));

        // (a) Generating: tick dirties every 100ms and advances throbber state.
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        let base = Instant::now();
        assert!(st.next_timer_deadline().is_some());
        let idx0 = st.throbber_state().index();

        assert!(!st.tick(base + Duration::from_millis(50)));
        assert_eq!(st.throbber_state().index(), idx0);

        assert!(st.tick(base + Duration::from_millis(100)));
        let idx1 = st.throbber_state().index();
        assert_ne!(idx1, idx0);

        assert!(!st.tick(base + Duration::from_millis(150)));
        assert!(st.tick(base + Duration::from_millis(200)));
        assert_ne!(st.throbber_state().index(), idx1);

        // (b) Leaving Generating for Structured / Raw / Failed / Idle stops all periodic redraws.
        let non_generating_states = [
            ReplyState::Done(sample_reply_output()),
            ReplyState::Done(ReplyOutput {
                raw: "raw text".to_string(),
                parsed: None,
                usage: Usage::default(),
            }),
            ReplyState::Failed {
                message: "failed".to_string(),
            },
            ReplyState::Idle,
        ];
        for reply_state in non_generating_states {
            st.apply_update(UiUpdate::Reply(reply_state));
            assert_eq!(st.next_timer_deadline(), None);
            assert!(!st.tick(Instant::now() + Duration::from_secs(10)));
        }
    }

    #[test]
    fn tab_and_shift_tab_cycle_visible_tabs_and_hide_player_when_closed() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let now = Instant::now();

        assert_eq!(st.active_tab(), ActiveTab::Live);
        assert_eq!(
            st.visible_tabs(),
            &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Settings]
        );

        // Tab cycles Live -> Sessions -> Settings -> Live when player is closed
        assert_eq!(
            st.handle_key(press(KeyCode::Tab), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Sessions);
        // Live-only keys (Enter/r) do not trigger replies while on Sessions tab
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), now),
            (false, TuiAction::None)
        );
        // Global quit still works on Sessions tab
        assert_eq!(
            st.handle_key(press(KeyCode::Char('q')), now),
            (false, TuiAction::Command(UiCommand::Quit))
        );
        assert_eq!(
            st.handle_key(press(KeyCode::Tab), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Settings);
        assert_eq!(
            st.handle_key(press(KeyCode::Tab), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Live);

        // Open player -> 4 tabs visible; Shift+Tab (BackTab) moves backward Live -> Settings -> Player -> Sessions
        st.set_player_open(true);
        assert_eq!(
            st.visible_tabs(),
            &[
                ActiveTab::Live,
                ActiveTab::Sessions,
                ActiveTab::Player,
                ActiveTab::Settings,
            ]
        );
        assert_eq!(
            st.handle_key(press(KeyCode::BackTab), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Settings);
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Player);
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT), now),
            (true, TuiAction::None)
        );
        assert_eq!(st.active_tab(), ActiveTab::Sessions);

        // Closing player while on Player tab falls back to Sessions
        st.set_active_tab(ActiveTab::Player);
        st.set_player_open(false);
        assert_eq!(st.active_tab(), ActiveTab::Sessions);
    }

    #[test]
    fn formats_recording_hms_and_single_cell_level_meter() {
        assert_eq!(format_elapsed_hms(0), "00:00:00");
        assert_eq!(format_elapsed_hms(754_000), "00:12:34");
        assert_eq!(format_elapsed_hms(3_661_500), "01:01:01");

        let meter = format_level_meter([0.0, 0.5, 1.0]);
        assert_eq!(meter.chars().count(), 3);
        assert_eq!(meter, "▁▅█");
        for ch in LEVEL_BLOCKS {
            let s = ch.to_string();
            assert_eq!(crate::wrap::display_width(&s), 1);
        }
    }

    #[test]
    fn u6_global_and_sessions_keys_emit_commands_rename_and_two_step_trash() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::SessionBackend;

        let backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::new(UtcOffset::UTC);
        assert!(st.apply_session_updates(backend.snapshot()));
        assert_eq!(st.sessions().len(), 3);

        let t0 = Instant::now();

        // Global F2 / F3 / F4 emit SessionCommands regardless of active tab
        assert_eq!(
            st.handle_key(press(KeyCode::F(2)), t0),
            (false, TuiAction::Session(SessionCommand::ToggleRecording))
        );
        assert_eq!(
            st.handle_key(press(KeyCode::F(3)), t0),
            (false, TuiAction::Session(SessionCommand::CycleMode))
        );
        assert_eq!(
            st.handle_key(press(KeyCode::F(4)), t0),
            (
                true,
                TuiAction::CommandAndSession(
                    UiCommand::ClearLive {
                        keep_from: SentenceId(0)
                    },
                    SessionCommand::NewSession
                )
            )
        );

        // Switch to Sessions tab and test navigation: Down / End / Home / Up
        let _ = st.handle_key(press(KeyCode::Tab), t0);
        assert_eq!(st.active_tab(), ActiveTab::Sessions);
        assert_eq!(st.session_selected(), 0);
        assert_eq!(
            st.handle_key(press(KeyCode::Down), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.session_selected(), 1);
        assert_eq!(
            st.handle_key(press(KeyCode::End), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.session_selected(), 2);
        assert_eq!(
            st.handle_key(press(KeyCode::Home), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.session_selected(), 0);

        // F5 -> ContinueSession on selected session
        let first_id = st.sessions()[0].id.clone();
        assert_eq!(
            st.handle_key(press(KeyCode::F(5)), t0),
            (
                false,
                TuiAction::Session(SessionCommand::ContinueSession(first_id.clone()))
            )
        );

        // F6 -> Inline rename: typing 'q' does NOT quit; Backspace edits; Enter emits Rename
        assert_eq!(
            st.handle_key(press(KeyCode::F(6)), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.rename_buffer(), Some("Weekly product meeting"));
        // Clear existing text with Backspace then type new name containing 'q'
        for _ in 0..22 {
            let _ = st.handle_key(press(KeyCode::Backspace), t0);
        }
        assert_eq!(st.rename_buffer(), Some(""));
        for ch in ['q', 'A', '회', '의'] {
            assert_eq!(
                st.handle_key(press(KeyCode::Char(ch)), t0),
                (true, TuiAction::None)
            );
        }
        assert_eq!(st.rename_buffer(), Some("qA회의"));
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (
                true,
                TuiAction::Session(SessionCommand::Rename {
                    id: first_id.clone(),
                    name: "qA회의".to_string(),
                })
            )
        );
        assert_eq!(st.rename_buffer(), None);

        // F6 + Esc cancels rename without emitting command
        let _ = st.handle_key(press(KeyCode::F(6)), t0);
        assert!(st.rename_buffer().is_some());
        assert_eq!(
            st.handle_key(press(KeyCode::Esc), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.rename_buffer(), None);

        // Delete two-step confirmation: 1st Delete arms pending_trash, 3s tick expires it
        assert_eq!(
            st.handle_key(press(KeyCode::Delete), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.pending_trash_id(), Some(&first_id));
        assert!(st.next_timer_deadline().is_some());
        assert!(!st.tick(t0 + Duration::from_secs(2)));
        assert!(st.tick(t0 + TRASH_CONFIRM_DURATION));
        assert_eq!(st.pending_trash_id(), None);

        // Delete twice within 3s on same row -> emits Trash(id)
        let _ = st.handle_key(press(KeyCode::Delete), t0);
        assert_eq!(
            st.handle_key(press(KeyCode::Delete), t0 + Duration::from_millis(500)),
            (
                true,
                TuiAction::Session(SessionCommand::Trash(first_id.clone()))
            )
        );
        assert_eq!(st.pending_trash_id(), None);

        // Enter on selected session -> emits OpenSession(id)
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (
                false,
                TuiAction::Session(SessionCommand::OpenSession(first_id))
            )
        );
    }

    #[test]
    fn u6_player_keys_and_session_updates_drive_tab_follow_seek_and_close() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::SessionBackend;

        let mut backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::new(UtcOffset::UTC);
        let _ = st.apply_session_updates(backend.snapshot());
        let t0 = Instant::now();

        // Opening session via SessionUpdate::Player switches to Player tab automatically
        let open_id = st.sessions()[0].id.clone();
        let updates = backend.handle(SessionCommand::OpenSession(open_id));
        assert!(st.apply_session_updates(updates));
        assert!(st.is_player_open());
        assert_eq!(st.active_tab(), ActiveTab::Player);
        assert!(st.is_player_following());
        assert_eq!(st.player_transcript().len(), 5);

        // Space -> PlayPause
        assert_eq!(
            st.handle_key(press(KeyCode::Char(' ')), t0),
            (false, TuiAction::Session(SessionCommand::PlayPause))
        );
        // Left/Right -> ±5s; Shift+Left/Right -> ±30s
        assert_eq!(
            st.handle_key(press(KeyCode::Left), t0),
            (false, TuiAction::Session(SessionCommand::SeekBy(-5_000)))
        );
        assert_eq!(
            st.handle_key(press(KeyCode::Right), t0),
            (false, TuiAction::Session(SessionCommand::SeekBy(5_000)))
        );
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT), t0),
            (false, TuiAction::Session(SessionCommand::SeekBy(-30_000)))
        );
        assert_eq!(
            st.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), t0),
            (false, TuiAction::Session(SessionCommand::SeekBy(30_000)))
        );

        // Down/Up -> disables follow and moves selected sentence; Enter -> SeekToLine
        assert_eq!(
            st.handle_key(press(KeyCode::Down), t0),
            (true, TuiAction::None)
        );
        assert!(!st.is_player_following());
        assert_eq!(st.player_selected(), 1);
        assert_eq!(
            st.handle_key(press(KeyCode::Down), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.player_selected(), 2);
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (false, TuiAction::Session(SessionCommand::SeekToLine(2)))
        );

        // End -> re-enables follow
        assert_eq!(
            st.handle_key(press(KeyCode::End), t0),
            (true, TuiAction::None)
        );
        assert!(st.is_player_following());

        // Esc -> ClosePlayer -> applying Player(Closed) hides Player tab & returns to Sessions
        assert_eq!(
            st.handle_key(press(KeyCode::Esc), t0),
            (false, TuiAction::Session(SessionCommand::ClosePlayer))
        );
        let close_updates = backend.handle(SessionCommand::ClosePlayer);
        assert!(st.apply_session_updates(close_updates));
        assert!(!st.is_player_open());
        assert_eq!(st.active_tab(), ActiveTab::Sessions);
        assert!(st.player_transcript().is_empty());
    }

    #[test]
    fn session_update_transcript_upsert_replaces_and_sorts_by_position() {
        use rtt_session_core::AudioPos;

        let mut st = TuiState::new(UtcOffset::UTC);
        let mk_line = |sentence: u64, offset_ms: u64, src: &str, ko: Option<&str>| TranscriptLine {
            sentence,
            pos: AudioPos { part: 1, offset_ms },
            end_ms: Some(offset_ms + 1_000),
            at: Timestamp::from_millis(1_795_521_600_000),
            source: src.to_string(),
            translation: ko.map(str::to_string),
            speaker: None,
            lang: None,
        };

        assert!(
            st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
                2,
                10_000,
                "Second",
                Some("둘째")
            )))
        );
        assert!(
            st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
                1,
                2_000,
                "First",
                Some("첫째")
            )))
        );
        // Should be sorted by offset_ms
        assert_eq!(st.player_transcript()[0].sentence, 1);
        assert_eq!(st.player_transcript()[1].sentence, 2);

        // Replacing same sentence id updates in place
        assert!(
            st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
                2,
                10_000,
                "Second updated",
                Some("둘째 수정")
            )))
        );
        assert_eq!(st.player_transcript().len(), 2);
        assert_eq!(st.player_transcript()[1].source, "Second updated");
    }

    #[test]
    fn r4_2_hides_partial_off_only_in_non_translate_modes_while_keeping_hotkey_and_notice() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            partial_translation_on: false,
            ..StatsSnapshot::default()
        }));

        // Translate mode keeps PARTIAL_OFF_TEXT unchanged.
        st.set_display_mode(DisplayMode::Translate);
        assert_eq!(
            st.active_alert().map(|a| a.text),
            Some("Partial translation off".to_string())
        );

        // Transcribe and RecordOnly hide PARTIAL_OFF_TEXT when hotkey is healthy.
        for mode in [DisplayMode::Transcribe, DisplayMode::RecordOnly] {
            st.set_display_mode(mode);
            assert_eq!(
                st.active_alert(),
                None,
                "mode {mode:?} must hide partial off"
            );
        }

        // When hotkey registration failed, non-translate modes show ONLY "Hotkey registration failed".
        st.mark_hotkey_failed();
        st.set_display_mode(DisplayMode::Translate);
        assert_eq!(
            st.active_alert().map(|a| a.text),
            Some("Hotkey registration failed · Partial translation off".to_string())
        );
        for mode in [DisplayMode::Transcribe, DisplayMode::RecordOnly] {
            st.set_display_mode(mode);
            assert_eq!(
                st.active_alert().map(|a| a.text),
                Some("Hotkey registration failed".to_string())
            );
        }

        // Notice remains visible in non-translate modes as well.
        st.apply_update(UiUpdate::Notice("Test notice".to_string()));
        st.set_display_mode(DisplayMode::Transcribe);
        assert_eq!(
            st.active_alert().map(|a| a.text),
            Some("Test notice".to_string())
        );
    }

    #[test]
    fn mu1_f9_cycles_mic_globally_and_explorer_takes_precedence() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let t0 = Instant::now();

        // Global F9 emits CycleMic on Live, Sessions, and Player tabs.
        assert_eq!(
            st.handle_key(press(KeyCode::F(9)), t0),
            (false, TuiAction::Session(SessionCommand::CycleMic))
        );
        st.set_active_tab(ActiveTab::Sessions);
        assert_eq!(
            st.handle_key(press(KeyCode::F(9)), t0),
            (false, TuiAction::Session(SessionCommand::CycleMic))
        );
        st.set_player_open(true);
        st.set_active_tab(ActiveTab::Player);
        assert_eq!(
            st.handle_key(press(KeyCode::F(9)), t0),
            (false, TuiAction::Session(SessionCommand::CycleMic))
        );

        // When explorer is open on Sessions tab, explorer receives F9 first (does NOT emit CycleMic).
        st.set_active_tab(ActiveTab::Sessions);
        let _ = st.handle_key(press(KeyCode::F(7)), t0);
        assert!(st.is_explorer_open());
        assert_eq!(
            st.handle_key(press(KeyCode::F(9)), t0),
            (false, TuiAction::None)
        );
        let _ = st.handle_key(press(KeyCode::Esc), t0);
        assert!(!st.is_explorer_open());

        // SessionUpdate::Mic updates mic_mode and mic_captions_state.
        assert!(st.apply_session_update(SessionUpdate::Mic {
            mode: MicMode::Transcribe,
            captions: MicCaptionsState::Pending,
        }));
        assert_eq!(st.mic_mode(), MicMode::Transcribe);
        assert_eq!(st.mic_captions_state(), &MicCaptionsState::Pending);
    }

    #[test]
    fn level_meter_uses_dbfs_scale() {
        let from_dbfs = |db: f32| 10.0_f32.powf(db / 20.0);
        let glyph_for = |level: Level| -> char {
            let v = normalize_level(level);
            let s = format_level_meter([v, v, v]);
            s.chars().next().expect("meter char")
        };

        // Silence, negative, and non-finite inputs map to '▁'.
        assert_eq!(
            glyph_for(Level {
                peak: 0.0,
                rms: 0.0
            }),
            '▁'
        );
        assert_eq!(
            glyph_for(Level {
                peak: -0.5,
                rms: -0.5
            }),
            '▁'
        );
        assert_eq!(
            glyph_for(Level {
                peak: f32::NAN,
                rms: f32::NAN
            }),
            '▁'
        );

        // Specified dBFS anchor points: -70 -> ▁, -60 -> ▁, -42 -> ▃, -33 -> ▄, -26 -> ▅, -6 -> ▇, 0 -> █.
        let cases: &[(f32, char)] = &[
            (-70.0, '▁'),
            (-60.0, '▁'),
            (-42.0, '▃'),
            (-33.0, '▄'),
            (-26.0, '▅'),
            (-6.0, '▇'),
            (0.0, '█'),
        ];
        for &(db, expected) in cases {
            let amp = from_dbfs(db);
            assert_eq!(
                glyph_for(Level {
                    peak: amp,
                    rms: amp
                }),
                expected,
                "{db} dBFS (rms={amp}) should render as {expected}"
            );
        }

        // Peak fallback when rms is 0 or non-finite.
        assert_eq!(
            glyph_for(Level {
                peak: from_dbfs(-33.0),
                rms: 0.0
            }),
            '▄'
        );
        assert_eq!(
            glyph_for(Level {
                peak: from_dbfs(-26.0),
                rms: f32::NAN
            }),
            '▅'
        );

        // Both primary level and mic_level in TuiState share the same dBFS scale.
        let mut st = TuiState::new(UtcOffset::UTC);
        let amp_sys = from_dbfs(-33.0);
        let amp_mic = from_dbfs(-26.0);
        let _ = st.apply_session_update(SessionUpdate::Recording(RecordingStatus::Active {
            session: SessionId("20261126-level".to_string()),
            name: "레벨".to_string(),
            part: 1,
            elapsed_ms: 1_000,
            level: Level {
                peak: amp_sys,
                rms: amp_sys,
            },
            mic_level: Some(Level {
                peak: amp_mic,
                rms: amp_mic,
            }),
        }));
        let badge = st.recording_badge().expect("active badge");
        assert_eq!(format_level_meter(badge.level_bars), "▁▁▄");
        assert_eq!(
            format_level_meter(badge.mic_level_bars.expect("mic bars")),
            "▁▁▅"
        );
    }

    #[test]
    fn t1_ctrl_l_keeps_trailing_open_entries_and_sends_keep_from_open_id() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(entry(
            1,
            "First done.",
            Some("첫째."),
            EntryState::Done,
        )));
        st.apply_update(UiUpdate::EntryUpsert(entry(
            2,
            "Second done.",
            Some("둘째."),
            EntryState::Done,
        )));
        st.apply_update(UiUpdate::EntryUpsert(entry(
            3,
            "Third still speaking",
            None,
            EntryState::Open,
        )));

        let t0 = Instant::now();
        let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
        let (changed, action) = st.handle_key(ctrl_l, t0);
        assert!(changed);
        assert_eq!(
            action,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(3)
            })
        );
        assert_eq!(st.live_floor(), SentenceId(3));
        assert_eq!(st.rows().len(), 1);
        assert_eq!(st.rows()[0].source, "Third still speaking");
    }

    #[test]
    fn t2_ctrl_l_clears_all_completed_entries_and_still_sends_command_when_empty() {
        let t0 = Instant::now();
        let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);

        // Empty state still emits ClearLive { keep_from: 0 }.
        let mut empty = TuiState::new(UtcOffset::UTC);
        assert_eq!(
            empty.handle_key(ctrl_l, t0),
            (
                true,
                TuiAction::Command(UiCommand::ClearLive {
                    keep_from: SentenceId(0)
                })
            )
        );
        assert!(empty.rows().is_empty());

        // Completed rows (including Translating, which is NOT Open) -> empty screen, keep_from = max_id + 1.
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(entry(
            4,
            "Done line.",
            Some("완료."),
            EntryState::Done,
        )));
        st.apply_update(UiUpdate::EntryUpsert(entry(
            5,
            "Closed translating line.",
            None,
            EntryState::Translating,
        )));
        let (changed, action) = st.handle_key(ctrl_l, t0);
        assert!(changed);
        assert_eq!(
            action,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(6)
            })
        );
        assert!(st.rows().is_empty());
        assert_eq!(st.live_floor(), SentenceId(6));
    }

    #[test]
    fn t3_after_clear_upserts_below_floor_are_dropped_and_at_or_above_floor_appear() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(entry(
            1,
            "Old translating.",
            None,
            EntryState::Translating,
        )));
        st.apply_update(UiUpdate::EntryUpsert(entry(
            2,
            "Old done.",
            Some("옛날."),
            EntryState::Done,
        )));

        let t0 = Instant::now();
        let (_, action) =
            st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
        assert_eq!(
            action,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(3)
            })
        );
        assert!(st.rows().is_empty());

        // Late translation completion for id=1 (< floor 3) must NOT revive row 1.
        st.apply_update(UiUpdate::EntryUpsert(entry(
            1,
            "Old translating.",
            Some("늦게 도착한 번역."),
            EntryState::Done,
        )));
        assert!(st.rows().is_empty());

        // New sentence id=3 (>= floor 3) appears normally.
        st.apply_update(UiUpdate::EntryUpsert(entry(
            3,
            "Fresh line.",
            Some("새 줄."),
            EntryState::Done,
        )));
        assert_eq!(st.rows().len(), 1);
        assert_eq!(st.rows()[0].source, "Fresh line.");
        assert_eq!(st.rows()[0].translation, "새 줄.");
    }

    #[test]
    fn t4_ctrl_l_supports_korean_ime_and_ignores_other_tabs_overlays_and_alt() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::SessionBackend;

        let t0 = Instant::now();
        let ctrl_korean = KeyEvent::new(KeyCode::Char('ㅣ'), KeyModifiers::CONTROL);
        let ctrl_alt_l = KeyEvent::new(
            KeyCode::Char('l'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);

        // Ctrl+Alt+L is ignored on Live tab.
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(entry(
            1,
            "Keep me.",
            Some("유지."),
            EntryState::Done,
        )));
        assert_eq!(st.handle_key(ctrl_alt_l, t0), (false, TuiAction::None));
        assert_eq!(st.rows().len(), 1);

        // Ctrl+ㅣ (Korean IME) clears on Live tab.
        assert_eq!(
            st.handle_key(ctrl_korean, t0),
            (
                true,
                TuiAction::Command(UiCommand::ClearLive {
                    keep_from: SentenceId(2)
                })
            )
        );
        assert!(st.rows().is_empty());

        // Add a fresh row (id=2), then test non-Live tabs, rename input, and explorer overlay.
        st.apply_update(UiUpdate::EntryUpsert(entry(
            2,
            "Stay intact.",
            Some("그대로."),
            EntryState::Done,
        )));
        let mut backend = FakeSessionBackend::new_demo();
        let _ = st.apply_session_updates(backend.snapshot());

        // Sessions tab -> ignored.
        st.set_active_tab(ActiveTab::Sessions);
        assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
        assert_eq!(st.rows().len(), 1);

        // Rename input active -> ignored.
        let _ = st.handle_key(press(KeyCode::F(6)), t0);
        assert!(st.rename_buffer().is_some());
        assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
        assert_eq!(st.rows().len(), 1);
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // File explorer overlay open -> ignored.
        let _ = st.handle_key(press(KeyCode::F(7)), t0);
        assert!(st.is_explorer_open());
        assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
        assert_eq!(st.rows().len(), 1);
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // Player tab -> ignored.
        let open_id = st.sessions()[0].id.clone();
        let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(open_id)));
        assert_eq!(st.active_tab(), ActiveTab::Player);
        assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
        assert_eq!(st.rows().len(), 1);
    }

    #[test]
    fn t5_f4_clears_live_and_emits_clear_live_before_new_session_on_all_tabs() {
        let t0 = Instant::now();
        for (idx, tab) in [ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
            .into_iter()
            .enumerate()
        {
            let mut st = TuiState::new(UtcOffset::UTC);
            let id = (idx as u64) + 10;
            st.apply_update(UiUpdate::EntryUpsert(entry(
                id,
                "Before F4.",
                Some("F4 이전."),
                EntryState::Done,
            )));
            if tab == ActiveTab::Player {
                st.set_player_open(true);
            }
            st.set_active_tab(tab);

            let (changed, action) = st.handle_key(press(KeyCode::F(4)), t0);
            assert!(changed, "F4 on {tab:?} must mark screen dirty");
            assert!(st.rows().is_empty(), "F4 on {tab:?} must clear live rows");
            assert_eq!(
                action,
                TuiAction::CommandAndSession(
                    UiCommand::ClearLive {
                        keep_from: SentenceId(id + 1)
                    },
                    SessionCommand::NewSession
                ),
                "F4 on {tab:?} must emit ClearLive then NewSession"
            );
        }
    }

    #[test]
    fn t6_ctrl_l_closes_open_reply_panel_and_resets_scroll_to_follow() {
        let mut st = TuiState::new(UtcOffset::UTC);
        for id in 1..=10 {
            st.apply_update(UiUpdate::EntryUpsert(entry(
                id,
                &format!("Line {id}."),
                Some(&format!("줄 {id}.")),
                EntryState::Done,
            )));
        }
        // Scroll up away from bottom follow and open the reply panel with a copied index.
        let _ = st.sync_scroll_metrics(30, 10);
        let t0 = Instant::now();
        let _ = st.handle_key(press(KeyCode::Up), t0);
        assert!(!st.is_following());

        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
        assert!(st.is_reply_open());
        let _ = st.handle_key(press(KeyCode::Char('1')), t0);
        assert_eq!(st.copied_index(), Some(0));

        let (changed, action) =
            st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
        assert!(changed);
        assert_eq!(
            action,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(11)
            })
        );
        assert!(!st.is_reply_open());
        assert!(!st.is_reply_generating());
        assert_eq!(st.copied_index(), None);
        assert!(st.is_following());
        assert!(st.rows().is_empty());
    }

    #[test]
    fn t8_runner_style_dispatch_still_forwards_sub_floor_upserts_to_fake_backend() {
        use crate::fake_backend::FakeSessionBackend;
        use rtt_session_core::SessionBackend;

        let mut backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::new(UtcOffset::UTC);
        let _ = st.apply_session_updates(backend.snapshot());
        // Start recording so FakeSessionBackend records incoming Done entries into the session.
        let _ = st.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));

        let pre_clear_open = entry(1, "Spoken before clear.", None, EntryState::Translating);
        let up1 = UiUpdate::EntryUpsert(pre_clear_open);
        let _ = st.apply_session_updates(backend.on_ui_update(&up1));
        st.apply_update(up1);

        // Clear live view -> floor becomes 2, live screen becomes empty.
        let t0 = Instant::now();
        let _ = st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
        assert_eq!(st.live_floor(), SentenceId(2));
        assert!(st.rows().is_empty());

        // Late translation completion for id=1 (< live_floor): runner feeds backend FIRST, then state.
        let late_done = UiUpdate::EntryUpsert(entry(
            1,
            "Spoken before clear.",
            Some("비우기 전 발화."),
            EntryState::Done,
        ));
        let session_updates = backend.on_ui_update(&late_done);
        st.apply_update(late_done);
        let _ = st.apply_session_updates(session_updates);

        // Live screen remains empty (L-2 / 3.3), while the session backend received and stored line 1 (L-5).
        assert!(st.rows().is_empty());
        let recorded_summary = st
            .sessions()
            .first()
            .expect("active recording session in list");
        assert!(
            recorded_summary.lines >= 1,
            "sub-floor EntryUpsert must still reach SessionBackend (L-5)"
        );
    }

    #[test]
    fn lang_t1_f10_opens_panel_closes_reply_and_esc_closes_without_command() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let t0 = Instant::now();
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        }));
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
        assert!(st.is_reply_open());
        assert!(!st.is_lang_panel_open());

        // F10 on Live tab opens language panel and closes reply dock (U-L1, T-1).
        let (changed, action) = st.handle_key(press(KeyCode::F(10)), t0);
        assert!(changed);
        assert_eq!(action, TuiAction::None);
        assert!(st.is_lang_panel_open());
        assert!(!st.is_reply_open());
        let panel = st.lang_panel().expect("panel open");
        assert_eq!(panel.selected_row, LangPanelRow::Caption);
        assert_eq!(panel.selected_caption, Some(CaptionLocale::EnUs));
        assert_eq!(panel.selected_target, Lang::Ko);

        // Change values then press Esc -> closes without emitting any command.
        let _ = st.handle_key(press(KeyCode::Right), t0);
        let _ = st.handle_key(press(KeyCode::Down), t0);
        let _ = st.handle_key(press(KeyCode::Right), t0);
        assert_eq!(
            st.handle_key(press(KeyCode::Esc), t0),
            (true, TuiAction::None)
        );
        assert!(!st.is_lang_panel_open());

        // Also opens in RecordOnly mode on Live tab (U-L1).
        st.set_display_mode(DisplayMode::RecordOnly);
        assert_eq!(
            st.handle_key(press(KeyCode::F(10)), t0),
            (true, TuiAction::None)
        );
        assert!(st.is_lang_panel_open());
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // Does not open on Sessions or Player tabs.
        st.set_active_tab(ActiveTab::Sessions);
        assert_eq!(
            st.handle_key(press(KeyCode::F(10)), t0),
            (false, TuiAction::None)
        );
        assert!(!st.is_lang_panel_open());
        st.set_player_open(true);
        st.set_active_tab(ActiveTab::Player);
        assert_eq!(
            st.handle_key(press(KeyCode::F(10)), t0),
            (false, TuiAction::None)
        );
        assert!(!st.is_lang_panel_open());
    }

    #[test]
    fn lang_t2_arrows_cycle_installed_and_all_targets_enter_emits_only_changed() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let t0 = Instant::now();
        let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: installed.clone(),
            target: Lang::Ko,
        }));

        // 1. Open and press Enter with no changes -> closes without sending commands.
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (true, TuiAction::None)
        );
        assert!(!st.is_lang_panel_open());

        // 2. Caption row cycles ONLY installed locales (wrap-around both directions).
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        let _ = st.handle_key(press(KeyCode::Right), t0);
        assert_eq!(
            st.lang_panel().expect("panel").selected_caption,
            Some(CaptionLocale::KoKr)
        );
        let _ = st.handle_key(press(KeyCode::Right), t0);
        assert_eq!(
            st.lang_panel().expect("panel").selected_caption,
            Some(CaptionLocale::EnUs)
        );
        let _ = st.handle_key(press(KeyCode::Left), t0);
        assert_eq!(
            st.lang_panel().expect("panel").selected_caption,
            Some(CaptionLocale::KoKr)
        );
        // Enter sends ONLY SetCaptionLocale (target unchanged).
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (
                true,
                TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
            )
        );
        assert!(!st.is_lang_panel_open());

        // 3. Target row cycles all 14 Lang::ALL values.
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        let _ = st.handle_key(press(KeyCode::Down), t0);
        assert_eq!(
            st.lang_panel().expect("panel").selected_row,
            LangPanelRow::Target
        );
        let mut seen = Vec::new();
        for _ in 0..Lang::ALL.len() {
            seen.push(st.lang_panel().expect("panel").selected_target);
            let _ = st.handle_key(press(KeyCode::Right), t0);
        }
        assert_eq!(seen.len(), 14);
        for lang in Lang::ALL {
            assert!(seen.contains(&lang), "missing target lang {lang:?}");
        }
        // Back to original Lang::Ko after 14 steps; move 1 step right -> Ja, Enter sends ONLY SetTarget.
        assert_eq!(st.lang_panel().expect("panel").selected_target, Lang::Ko);
        let _ = st.handle_key(press(KeyCode::Right), t0);
        assert_eq!(st.lang_panel().expect("panel").selected_target, Lang::Ja);
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (
                true,
                TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
            )
        );

        // 4. Changing both caption and target sends both commands on Enter.
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        let _ = st.handle_key(press(KeyCode::Right), t0); // EnUs -> KoKr
        let _ = st.handle_key(press(KeyCode::Down), t0);
        let _ = st.handle_key(press(KeyCode::Left), t0); // Ko -> En
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), t0),
            (
                true,
                TuiAction::Sessions(vec![
                    SessionCommand::SetCaptionLocale(CaptionLocale::KoKr),
                    SessionCommand::SetTarget(Lang::En),
                ])
            )
        );
    }

    #[test]
    fn lang_t3_panel_ignores_other_keys_and_allows_ctrl_c_quit() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let t0 = Instant::now();
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        }));
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        assert!(st.is_lang_panel_open());

        let ignored = [
            press(KeyCode::Char('q')),
            press(KeyCode::Char('Q')),
            press(KeyCode::Char('ㅂ')),
            press(KeyCode::Char('r')),
            press(KeyCode::Char(' ')),
            press(KeyCode::Char('1')),
            press(KeyCode::Char('a')),
            press(KeyCode::Char('가')),
            press(KeyCode::Tab),
            press(KeyCode::BackTab),
            press(KeyCode::F(2)),
            press(KeyCode::F(3)),
            press(KeyCode::F(4)),
            press(KeyCode::F(9)),
            press(KeyCode::F(10)),
            press(KeyCode::PageUp),
            press(KeyCode::PageDown),
            press(KeyCode::End),
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
        ];
        for key in ignored {
            assert_eq!(
                st.handle_key(key, t0),
                (false, TuiAction::None),
                "key {key:?} must be ignored while F10 panel is open"
            );
            assert!(st.is_lang_panel_open());
            assert_eq!(st.active_tab(), ActiveTab::Live);
        }

        // Ctrl+C still quits even while F10 panel is open (T-3).
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(
            st.handle_key(ctrl_c, t0),
            (false, TuiAction::Command(UiCommand::Quit))
        );
    }

    #[test]
    fn lang_t4_one_shot_alerts_for_same_language_needs_restart_and_failed() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];

        // Normal En -> Ko: no alert.
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: installed.clone(),
            target: Lang::Ko,
        }));
        assert_eq!(st.active_alert(), None);

        // Transition to same language Ko -> Ko in Translate mode -> one-shot non-error notice.
        let same = LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
            installed: installed.clone(),
            target: Lang::Ko,
        };
        assert!(st.apply_session_update(SessionUpdate::Languages(same.clone())));
        let alert = st.active_alert().expect("same-language alert");
        assert_eq!(
            alert.text,
            "Caption language and target language are the same, so nothing is translated"
        );
        assert!(!alert.is_error);

        // Clear alert manually (e.g. F9) and re-send identical Languages update -> does NOT re-fire.
        let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
        assert_eq!(st.active_alert(), None);
        assert!(!st.apply_session_update(SessionUpdate::Languages(same)));
        assert_eq!(st.active_alert(), None);

        // NeedsRestart -> one-shot non-error notice.
        let needs_restart = LanguageStatus {
            caption: CaptionLocaleState::NeedsRestart {
                to: CaptionLocale::KoKr,
            },
            installed: installed.clone(),
            target: Lang::En,
        };
        assert!(st.apply_session_update(SessionUpdate::Languages(needs_restart.clone())));
        let nr_alert = st.active_alert().expect("needs-restart alert");
        assert_eq!(nr_alert.text, "Restart Live Captions to switch to Korean");
        assert!(!nr_alert.is_error);

        // Duplicate NeedsRestart does not re-fire after clearing.
        let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
        assert!(!st.apply_session_update(SessionUpdate::Languages(needs_restart)));
        assert_eq!(st.active_alert(), None);

        // Failed -> one-shot RED error alert.
        let failed = LanguageStatus {
            caption: CaptionLocaleState::Failed {
                to: CaptionLocale::KoKr,
                reason: "registry write failed".to_string(),
            },
            installed,
            target: Lang::En,
        };
        assert!(st.apply_session_update(SessionUpdate::Languages(failed.clone())));
        let fail_alert = st.active_alert().expect("failed alert");
        assert_eq!(
            fail_alert.text,
            "Could not switch to Korean: registry write failed"
        );
        assert!(fail_alert.is_error);

        // Duplicate Failed does not re-fire after clearing.
        let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
        assert!(!st.apply_session_update(SessionUpdate::Languages(failed)));
        assert_eq!(st.active_alert(), None);
    }
}
