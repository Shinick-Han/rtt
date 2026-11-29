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
use rtt_uicommon::history::UpsertAction;
use throbber_widgets_tui::ThrobberState;
use time::{OffsetDateTime, UtcOffset};

use crate::explorer::AudioFileExplorer;
use crate::hit::{HitMap, HitTarget, MouseInput, MouseTracker};
use crate::keymap::{self, Action, KeyContext};
use crate::screens::live::LiveScreen;
use crate::screens::player::PlayerScreen;
use crate::screens::sessions::SessionsScreen;
use crate::screens::settings::{
    DestinationPickerState, ModelPickerState, ModelPickerUpdateResult, ReviewDbPickerState,
    SettingsSubView, SettingsTabState,
};
use crate::theme::Theme;

#[cfg(test)]
pub(crate) mod tests;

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

/// In-memory view state for the RTT terminal UI.
#[derive(Debug)]
pub struct TuiState {
    pub(crate) local_offset: UtcOffset,
    pub(crate) theme: Theme,
    pub(crate) active_tab: ActiveTab,
    pub(crate) display_mode: DisplayMode,
    pub(crate) mic_mode: MicMode,
    pub(crate) mic_captions_state: MicCaptionsState,
    pub(crate) language_status: LanguageStatus,
    pub(crate) lang_alert_active: bool,
    pub(crate) recording_badge: Option<RecordingBadge>,
    pub(crate) recording_session_id: Option<SessionId>,
    pub(crate) level_history: [f32; 3],
    pub(crate) mic_level_history: [f32; 3],

    pub(crate) source_banner: String,
    pub(crate) source_banner_error: bool,
    pub(crate) notice_text: String,
    pub(crate) last_stats: StatsSnapshot,
    pub(crate) hotkey_failed: bool,
    pub(crate) session_alert: Option<AlertLine>,

    pub(crate) throbber_state: ThrobberState,
    pub(crate) next_spinner_tick: Option<Instant>,

    pub(crate) settings_status: SettingsStatus,
    pub(crate) key_state_known: bool,
    pub(crate) exe_path_display: String,

    pub(crate) mouse_enabled: bool,
    pub(crate) hit_map: HitMap,
    pub(crate) mouse_tracker: MouseTracker,

    pub(crate) live: LiveScreen,
    pub(crate) sessions: SessionsScreen,
    pub(crate) player: PlayerScreen,
    pub(crate) settings: SettingsTabState,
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
            display_mode: DisplayMode::Translate,
            mic_mode: MicMode::Off,
            mic_captions_state: MicCaptionsState::Off,
            language_status: LanguageStatus {
                caption: CaptionLocaleState::Unknown,
                installed: Vec::new(),
                target: Lang::Ko,
            },
            lang_alert_active: false,
            recording_badge: None,
            recording_session_id: None,
            level_history: [0.0; 3],
            mic_level_history: [0.0; 3],
            source_banner: String::new(),
            source_banner_error: false,
            notice_text: String::new(),
            last_stats: StatsSnapshot {
                partial_translation_on: true,
                ..StatsSnapshot::default()
            },
            hotkey_failed: false,
            session_alert: None,
            throbber_state: ThrobberState::default(),
            next_spinner_tick: None,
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
            exe_path_display: String::new(),
            mouse_enabled: true,
            hit_map: HitMap::new(),
            mouse_tracker: MouseTracker::new(),
            live: LiveScreen::new(),
            sessions: SessionsScreen::new(),
            player: PlayerScreen::new(),
            settings: SettingsTabState::new(),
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
        &self.sessions.dir_display
    }

    /// Sets the display path shown on line 0 of the Sessions screen (U-7).
    pub fn set_sessions_dir_display(&mut self, path: impl Into<String>) {
        self.sessions.dir_display = path.into();
    }

    /// Returns the starting directory used when opening the audio file explorer (U-9).
    #[must_use]
    pub fn last_open_dir(&self) -> Option<&Path> {
        self.sessions.last_open_dir.as_deref()
    }

    /// Sets the starting directory used when opening the audio file explorer (U-9).
    pub fn set_last_open_dir(&mut self, dir: Option<PathBuf>) {
        self.sessions.last_open_dir = dir;
    }

    /// Returns the currently selected screen tab.
    #[must_use]
    pub fn active_tab(&self) -> ActiveTab {
        self.active_tab
    }

    /// Sets the active screen tab (ignores `ActiveTab::Player` if the player is closed).
    pub fn set_active_tab(&mut self, tab: ActiveTab) {
        if tab == ActiveTab::Player && !self.player.open {
            return;
        }
        self.active_tab = tab;
    }

    /// Returns whether the audio player tab is open and visible in the top border (U-2).
    #[must_use]
    pub fn is_player_open(&self) -> bool {
        self.player.open
    }

    /// Sets whether the audio player is open. Closing while on the Player tab switches to Sessions.
    pub fn set_player_open(&mut self, open: bool) {
        self.player.open = open;
        if !open && self.active_tab == ActiveTab::Player {
            self.active_tab = ActiveTab::Sessions;
        }
    }

    /// Returns the ordered list of currently visible tabs (omitting `Player` when closed,
    /// `session-plan` U-2, `onboard-plan` U-4, `liveui-plan` L-1).
    #[must_use]
    pub fn visible_tabs(&self) -> &'static [ActiveTab] {
        if self.player.open {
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
            self.sessions.pending_trash = None;
            self.settings.pending_key_remove = None;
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
        self.live.notes_pane
    }

    /// Sets whether the Live notes pane preference is enabled (`tui.json` `notes_pane`, L-6).
    pub fn set_notes_pane(&mut self, visible: bool) {
        self.live.notes_pane = visible;
        if !visible {
            self.live.notes_pane_temp_shown = false;
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns `true` when `notes_view` contains at least one keynote, a non-idle summary,
    /// or a non-idle brief review status.
    #[must_use]
    pub fn has_notes_content(&self) -> bool {
        !self.live.notes_view.keynotes.is_empty()
            || !matches!(self.live.notes_view.summary, SummaryState::Idle)
            || !matches!(self.live.notes_view.review, ReviewState::Idle)
    }

    /// Returns `true` when the Live notes pane should be shown if terminal space permits (L-6, L-8).
    ///
    /// When automatic live notes are disabled (`Live notes Off`) and there are no keynotes or
    /// summary to show yet, the pane takes no space even if `notes_pane == true`, unless revealed
    /// explicitly via `n` or `F8`.
    #[must_use]
    pub fn should_show_notes_pane(&self) -> bool {
        if self.live.notes_pane_temp_shown {
            return true;
        }
        if !self.live.notes_pane {
            return false;
        }
        self.settings_status.notes_enabled || self.has_notes_content()
    }

    /// Returns `true` when the Live notes pane is currently visible on screen (L-7).
    #[must_use]
    pub fn is_notes_pane_visible(&self) -> bool {
        self.should_show_notes_pane() && self.live.notes_pane_rendered.unwrap_or(true)
    }

    /// Records whether the latest frame actually rendered the Live notes pane (L-3, L-4, L-7, L-10).
    ///
    /// Resets [`LiveFocus`] to [`LiveFocus::Translation`] whenever the pane is hidden.
    pub(crate) fn set_notes_pane_rendered(&mut self, rendered: bool) {
        self.live.notes_pane_rendered = Some(rendered);
        if !rendered {
            self.live.live_focus = LiveFocus::Translation;
        }
    }

    /// Returns the effective focus inside the Live tab (always `Translation` if notes are hidden, L-7).
    #[must_use]
    pub fn live_focus(&self) -> LiveFocus {
        if self.is_notes_pane_visible() {
            self.live.live_focus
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
        let changed = self.live.live_focus != target;
        self.live.live_focus = target;
        changed
    }

    /// Toggles the Live notes pane (`n` / Korean IME `n`-key alias) and schedules saving
    /// `notes_pane` to `tui.json` (L-6).
    pub fn toggle_notes_pane(&mut self) -> bool {
        if self.should_show_notes_pane() {
            self.live.notes_pane = false;
            self.live.notes_pane_temp_shown = false;
            self.live.live_focus = LiveFocus::Translation;
        } else {
            self.live.notes_pane = true;
            // When Live notes is Off and empty, temp_shown reveals the N-C2 notice (L-6).
            self.live.notes_pane_temp_shown =
                !self.settings_status.notes_enabled && !self.has_notes_content();
        }
        self.live.pending_notes_pane_save = Some(self.live.notes_pane);
        true
    }

    /// Takes a pending `notes_pane` value to persist into `tui.json`, if toggled via `n` (L-6).
    pub fn take_pending_notes_pane_save(&mut self) -> Option<bool> {
        self.live.pending_notes_pane_save.take()
    }

    /// Records the starting column of the value text inside the F10 language panel.
    pub(crate) fn set_lang_panel_value_x(&mut self, x: u16) {
        self.live.lang_panel_value_x = x;
    }

    /// Returns the starting column of the value text inside the F10 language panel.
    pub(crate) fn lang_panel_value_x(&self) -> u16 {
        self.live.lang_panel_value_x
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
            && matches!(self.settings.sub_view, SettingsSubView::KeyInput(_)))
    }

    /// Evaluates whether the active modal (if any) permits a mouse interaction on `target` (M-8).
    fn modal_allows_target(&self, target: HitTarget) -> bool {
        if matches!(target, HitTarget::Key(_) | HitTarget::KeyWith(_, _)) {
            return true;
        }
        if self.sessions.rename_input.is_some() {
            return false;
        }
        if self.sessions.explorer.is_some() {
            return matches!(target, HitTarget::ExplorerRow(_));
        }
        if self.live.lang_panel.is_some() {
            return matches!(target, HitTarget::LangPanelRow(_));
        }
        if self.active_tab == ActiveTab::Settings && self.settings.captures_all_keys() {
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
            HitTarget::SessionRow(_) | HitTarget::ExplorerRow(_) => self.mouse_sessions(input, now),
            HitTarget::PlayerLine(_) | HitTarget::PlayerProgress { .. } => {
                self.mouse_player(input, now)
            }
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
        self.live.lang_panel.is_some()
    }

    /// Returns the open F10 language selection panel state, if open (U-L1).
    #[must_use]
    pub fn lang_panel(&self) -> Option<&LangPanelState> {
        self.live.lang_panel.as_ref()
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
        &self.sessions.items
    }

    /// Returns the highlighted row index in the Sessions list.
    #[must_use]
    pub fn session_selected(&self) -> usize {
        self.sessions.selected
    }

    /// Returns the current inline rename input buffer if rename mode (`F6`) is active.
    #[must_use]
    pub fn rename_buffer(&self) -> Option<&str> {
        self.sessions
            .rename_input
            .as_ref()
            .map(|r| r.buffer.as_str())
    }

    /// Returns the session ID awaiting a second `Delete` confirmation, if any.
    #[must_use]
    pub fn pending_trash_id(&self) -> Option<&SessionId> {
        self.sessions.pending_trash.as_ref().map(|p| &p.id)
    }

    /// Returns `true` when the file explorer overlay (`F7`) is open.
    #[must_use]
    pub fn is_explorer_open(&self) -> bool {
        self.sessions.explorer.is_some()
    }

    /// Returns an immutable reference to the active file explorer overlay, if open.
    #[must_use]
    pub fn explorer(&self) -> Option<&AudioFileExplorer> {
        self.sessions.explorer.as_ref()
    }

    /// Returns a mutable reference to the active file explorer overlay, if open.
    pub fn explorer_mut(&mut self) -> Option<&mut AudioFileExplorer> {
        self.sessions.explorer.as_mut()
    }

    /// Returns the current [`PlayerStatus`] pushed by `SessionUpdate::Player`.
    #[must_use]
    pub fn player_status(&self) -> &PlayerStatus {
        &self.player.status
    }

    /// Returns the transcript lines loaded for the open player session.
    #[must_use]
    pub fn player_transcript(&self) -> &[TranscriptLine] {
        &self.player.transcript
    }

    /// Returns whether the player transcript view is currently following `current_line`.
    #[must_use]
    pub fn is_player_following(&self) -> bool {
        self.player.follow
    }

    /// Returns the currently selected transcript line index in the Player screen.
    #[must_use]
    pub fn player_selected(&self) -> usize {
        self.player.selected
    }

    /// Returns the latest notice/error emitted by [`SessionBackend`], if any.
    #[must_use]
    pub fn session_alert(&self) -> Option<&AlertLine> {
        self.session_alert.as_ref()
    }

    /// Returns the formatted history rows in chronological order (oldest first).
    #[must_use]
    pub fn rows(&self) -> &[FormattedRow] {
        &self.live.rows
    }

    /// Returns whether the history viewport is currently following the newest entry.
    #[must_use]
    pub fn is_following(&self) -> bool {
        self.live.follow
    }

    /// Returns the current top scroll line offset inside the virtual history buffer.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.live.scroll_top
    }

    /// Returns `true` when the structured reply area is visible.
    #[must_use]
    pub fn is_reply_open(&self) -> bool {
        self.live.reply_open && !self.live.reply_generating
    }

    /// Returns `true` while a reply suggestion is being generated.
    #[must_use]
    pub fn is_reply_generating(&self) -> bool {
        self.live.reply_generating
    }

    /// Returns the currently loaded structured reply `(text, optional_gloss)` pairs.
    #[must_use]
    pub fn reply_options(&self) -> &[(String, Option<String>)] {
        &self.live.reply_options
    }

    /// Returns the index of the reply option currently showing `"Copied"`, if any.
    #[must_use]
    pub fn copied_index(&self) -> Option<usize> {
        self.live.copied_index
    }

    /// Returns the deadline when the `"Copied"` indicator expires, if active.
    #[must_use]
    pub fn copied_until(&self) -> Option<Instant> {
        self.live.copied_until
    }

    /// Returns the earliest active timer deadline (copy feedback expiry, reply/settings spinner tick,
    /// or 3-second trash/key-delete confirmation expiry), or `None` when no timer is active.
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for candidate in [
            self.live.copied_until,
            self.next_spinner_tick,
            self.sessions.pending_trash.as_ref().map(|p| p.expires_at),
            self.settings.pending_key_remove,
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
        &self.settings
    }

    /// Returns a mutable reference to the Settings tab UI state (U-4).
    pub fn settings_tab_mut(&mut self) -> &mut SettingsTabState {
        &mut self.settings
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
        &self.live.notes_view
    }

    /// Returns the latest [`ExportState`] for the current note (`notes-plan` N-C7).
    #[must_use]
    pub fn notes_export(&self) -> &ExportState {
        &self.live.notes_export
    }

    /// Returns the latest pending-review count pushed to the UI (`review-plan` 4.1, R-18).
    #[must_use]
    pub fn review_status(&self) -> ReviewStatus {
        self.live.review_status
    }

    /// Returns whether the Notes tab viewport is currently following the bottom (`notes-plan` N-U3).
    #[must_use]
    pub fn is_notes_following(&self) -> bool {
        self.live.notes_follow
    }

    /// Returns the current top scroll line offset on the Notes tab (`notes-plan` N-U3).
    #[must_use]
    pub fn notes_scroll_top(&self) -> usize {
        self.live.notes_scroll_top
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
        if self.live.reply_plain_is_error && !self.live.reply_plain_text.is_empty() {
            return Some(AlertLine {
                text: self.live.reply_plain_text.clone(),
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
        if !self.live.reply_open
            && !self.live.reply_generating
            && self.live.reply_plain_is_raw
            && !self.live.reply_plain_text.is_empty()
        {
            return Some(AlertLine {
                text: self.live.reply_plain_text.clone(),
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

    pub(crate) fn is_same_language_in_translate(&self) -> bool {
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
            SessionUpdate::Mode(mode) => self.apply_mode_update(mode),
            SessionUpdate::Recording(status) => self.apply_recording_update(status),
            SessionUpdate::List(list) => self.sessions.apply_list(list),
            SessionUpdate::Player(status) => self.apply_player_status(status),
            SessionUpdate::Transcript(lines) => self.player.apply_transcript(lines),
            SessionUpdate::TranscriptUpsert(line) => self.player.apply_transcript_upsert(line),
            SessionUpdate::Notice(text) => self.apply_alert_update(text, false),
            SessionUpdate::Mic { mode, captions } => {
                let changed = self.mic_mode != mode || self.mic_captions_state != captions;
                self.mic_mode = mode;
                self.mic_captions_state = captions;
                changed
            }
            SessionUpdate::Languages(status) => self.apply_languages_update(status),
            SessionUpdate::Error(text) => self.apply_alert_update(text, true),
        }
    }

    fn apply_mode_update(&mut self, mode: WorkMode) -> bool {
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

    fn apply_recording_update(&mut self, status: RecordingStatus) -> bool {
        match status {
            RecordingStatus::Idle => {
                let changed = self.recording_badge.is_some() || self.recording_session_id.is_some();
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
        }
    }

    fn apply_alert_update(&mut self, text: String, is_error: bool) -> bool {
        let next = if text.is_empty() {
            None
        } else {
            Some(AlertLine {
                text,
                is_error,
                is_raw: false,
            })
        };
        let changed = self.session_alert != next;
        self.session_alert = next;
        self.lang_alert_active = false;
        changed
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
                    self.live.max_seen_id = Some(match self.live.max_seen_id {
                        Some(prev) => prev.max(entry.id),
                        None => entry.id,
                    });
                }
                let start = self.live.history_index.load(&entries);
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
                self.live.rows = rows;
                self.live.row_meta = row_meta;
                if self.live.live_floor > SentenceId(0) {
                    self.retain_rows_from_floor();
                }
                self.live.follow = true;
                self.live.pending_evicted_rows = 0;
            }
            UiUpdate::EntryUpsert(entry) => {
                self.live.max_seen_id = Some(match self.live.max_seen_id {
                    Some(prev) => prev.max(entry.id),
                    None => entry.id,
                });
                if entry.id < self.live.live_floor {
                    return;
                }
                let row = format_entry(&entry, self.local_offset);
                match self.live.history_index.upsert(entry.id) {
                    UpsertAction::Replaced { index } => {
                        if index < self.live.rows.len() {
                            self.live.rows[index] = row;
                            self.live.row_meta[index] = (entry.id, entry.state);
                        }
                    }
                    UpsertAction::Appended { evicted } => {
                        if evicted > 0 {
                            let drop_n = evicted.min(self.live.rows.len());
                            self.live.rows.drain(0..drop_n);
                            self.live.row_meta.drain(0..drop_n);
                            if !self.live.follow {
                                self.live.pending_evicted_rows =
                                    self.live.pending_evicted_rows.saturating_add(drop_n);
                            }
                        }
                        self.live.rows.push(row);
                        self.live.row_meta.push((entry.id, entry.state));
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
                if view.id != self.live.notes_view.id {
                    self.live.notes_follow = true;
                    self.live.notes_scroll_top = 0;
                    if view.id.is_none() {
                        self.live.notes_export = ExportState::Local;
                    }
                    self.live.last_pipeline_review = view.review.clone();
                } else if view.review != self.live.last_pipeline_review {
                    self.live.last_pipeline_review = view.review.clone();
                } else {
                    // Preserve any asynchronous NotesReview state pushed by NotesService
                    // when pipeline refreshes lines/keynotes without changing review state.
                    view.review = self.live.notes_view.review.clone();
                }
                self.live.notes_view = view;
            }
            UiUpdate::NotesExport(export) => {
                self.live.notes_export = export;
            }
            UiUpdate::NotesReview { id, state } => {
                if self.live.notes_view.id.as_ref() == Some(&id) {
                    self.live.notes_view.review = state;
                }
            }
            UiUpdate::ReviewStatus(status) => {
                self.live.review_status = status;
            }
        }
    }

    fn apply_reply(&mut self, state: &ReplyState) {
        self.live.copied_index = None;
        self.live.copied_until = None;
        match format_reply_state(state) {
            FormattedReply::Idle => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
            }
            FormattedReply::Generating => {
                self.live.reply_open = false;
                if !self.live.reply_generating {
                    self.throbber_state = ThrobberState::default();
                    self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                }
                self.live.reply_generating = true;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
            }
            FormattedReply::Structured { replies } => {
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text.clear();
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = false;
                self.live.reply_options = replies;
                self.live.reply_open = true;
            }
            FormattedReply::Raw { text } => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text = text;
                self.live.reply_plain_is_error = false;
                self.live.reply_plain_is_raw = true;
            }
            FormattedReply::Failed { message } => {
                self.live.reply_open = false;
                self.live.reply_generating = false;
                self.next_spinner_tick = None;
                self.live.reply_plain_text = message;
                self.live.reply_plain_is_error = true;
                self.live.reply_plain_is_raw = false;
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
        self.live.last_total_lines = total_lines;
        self.live.last_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);

        if self.live.pending_evicted_rows > 0 {
            let approx_evicted_lines = self.live.pending_evicted_rows.saturating_mul(3);
            self.live.scroll_top = self.live.scroll_top.saturating_sub(approx_evicted_lines);
            self.live.pending_evicted_rows = 0;
        }

        if self.live.follow || self.live.scroll_top > max_scroll {
            self.live.scroll_top = max_scroll;
        }
        self.live.scroll_top
    }

    /// Updates Sessions list scroll geometry so `session_selected` stays inside the viewport.
    pub(crate) fn sync_session_list_scroll(&mut self, viewport_height: usize) -> usize {
        self.sessions.viewport_height = viewport_height;
        let total = self.sessions.items.len();
        if viewport_height == 0 || total == 0 {
            self.sessions.scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.sessions.selected < self.sessions.scroll_top {
            self.sessions.scroll_top = self.sessions.selected;
        } else if self.sessions.selected >= self.sessions.scroll_top.saturating_add(viewport_height)
        {
            self.sessions.scroll_top = self
                .sessions
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.sessions.scroll_top = self.sessions.scroll_top.min(max_scroll);
        self.sessions.scroll_top
    }

    /// Updates Player transcript scroll geometry so the focused line range stays inside the viewport.
    pub(crate) fn sync_player_scroll(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
        focus_range: Option<(usize, usize)>,
    ) -> usize {
        if viewport_height == 0 || total_lines == 0 {
            self.player.scroll_top = 0;
            return 0;
        }
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if let Some((start, end)) = focus_range {
            if start < self.player.scroll_top {
                self.player.scroll_top = start;
            } else if end > self.player.scroll_top.saturating_add(viewport_height) {
                self.player.scroll_top = end.saturating_sub(viewport_height);
            }
        }
        self.player.scroll_top = self.player.scroll_top.min(max_scroll);
        self.player.scroll_top
    }

    /// Updates Notes tab scroll geometry computed by the renderer and returns the effective
    /// `notes_scroll_top` offset (`notes-plan` N-U3).
    pub(crate) fn sync_notes_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.live.notes_total_lines = total_lines;
        self.live.notes_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);
        if self.live.notes_follow || self.live.notes_scroll_top > max_scroll {
            self.live.notes_scroll_top = max_scroll;
        }
        self.live.notes_scroll_top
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
        if let Some(deadline) = self.live.copied_until {
            if now >= deadline {
                self.live.copied_index = None;
                self.live.copied_until = None;
                changed = true;
            }
        }
        if let Some(ref pending) = self.sessions.pending_trash {
            if now >= pending.expires_at {
                self.sessions.pending_trash = None;
                changed = true;
            }
        }
        if self.settings.expire_timers(now) {
            changed = true;
        }
        if self.live.reply_generating || self.settings.is_busy() {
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
                if self.settings.pending_enable_review {
                    self.settings.pending_enable_review = false;
                    if !self.settings_status.notes_review {
                        return (true, Some(SettingsCommand::SetReview(true)));
                    }
                }
                (changed, None)
            }
            SettingsUpdate::Applied(status) => {
                self.settings_status = status;
                self.key_state_known = true;
                self.settings.sub_view = SettingsSubView::Overview;
                self.settings.alert = None;
                self.settings.pending_key_remove = None;
                if !self.live.reply_generating {
                    self.next_spinner_tick = None;
                }
                (true, None)
            }
            SettingsUpdate::Busy(task) => {
                if let SettingsSubView::KeyInput(ref mut input) = self.settings.sub_view {
                    if task == SettingsTask::Listing {
                        input.set_busy(true);
                    }
                } else if let SettingsSubView::ModelPicker(ref mut picker) = self.settings.sub_view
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
                match self.settings.sub_view {
                    SettingsSubView::KeyInput(_) => {
                        let picker = ModelPickerState::new(
                            ModelPurpose::Translate,
                            pending,
                            chat,
                            speech_count,
                            None,
                        );
                        self.settings.sub_view = SettingsSubView::ModelPicker(picker);
                        if !self.live.reply_generating {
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
                        self.settings.sub_view = SettingsSubView::ModelPicker(picker);
                        if !self.live.reply_generating {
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
                        self.settings.translate_probe = Some((model.clone(), latency_ms));
                    }
                    ModelPurpose::Reply => {
                        self.settings.reply_probe = Some((model.clone(), latency_ms));
                    }
                    ModelPurpose::Notes => {
                        if model.is_empty() {
                            self.settings.notes_probe = None;
                        } else {
                            self.settings.notes_probe = Some((model.clone(), latency_ms));
                        }
                    }
                }
                if let SettingsSubView::ModelPicker(ref mut picker) = self.settings.sub_view {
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
                            self.settings.sub_view = SettingsSubView::Overview;
                            (true, None)
                        }
                    };
                }
                (true, None)
            }
            SettingsUpdate::Failed { task, reason } => {
                if !self.live.reply_generating {
                    self.next_spinner_tick = None;
                }
                if task == SettingsTask::SavingNotes {
                    self.settings.pending_enable_review = false;
                }
                match &mut self.settings.sub_view {
                    SettingsSubView::KeyInput(input) if task == SettingsTask::Listing => {
                        input.set_error(reason);
                        (true, None)
                    }
                    SettingsSubView::LoadingModels { .. } if task == SettingsTask::Listing => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        self.settings.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                    SettingsSubView::LoadingDestinations
                        if task == SettingsTask::ListingDestinations =>
                    {
                        self.settings.sub_view = SettingsSubView::Overview;
                        self.settings.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                    SettingsSubView::LoadingReviewDatabases { .. }
                        if task == SettingsTask::ListingReviewDatabases =>
                    {
                        self.settings.sub_view = SettingsSubView::Overview;
                        self.settings.alert = Some(AlertLine {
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
                        self.settings.alert = Some(AlertLine {
                            text: reason,
                            is_error: true,
                            is_raw: false,
                        });
                        (true, None)
                    }
                }
            }
            SettingsUpdate::Destinations { items, problems } => {
                if matches!(self.settings.sub_view, SettingsSubView::LoadingDestinations) {
                    let picker = DestinationPickerState::new(
                        items,
                        problems,
                        &self.settings_status.notes_export,
                    );
                    self.settings.sub_view = SettingsSubView::DestinationPicker(picker);
                    if !self.live.reply_generating {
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
                } = self.settings.sub_view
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
                    self.settings.sub_view = SettingsSubView::ReviewDbPicker(picker);
                    if !self.live.reply_generating {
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
            return match &mut self.settings.sub_view {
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
        self.live.live_floor
    }

    /// Clears completed sentences from the live view while preserving any contiguous trailing
    /// `EntryState::Open` sentences, resets scroll to bottom-follow, closes the reply dock,
    /// advances the monotonic `live_floor`, and returns `keep_from` for [`UiCommand::ClearLive`]
    /// (docs/live-clear-plan.md 3.3, L-2, L-3).
    pub fn clear_live(&mut self) -> SentenceId {
        let mut trailing_open_start: Option<usize> = None;
        for idx in (0..self.live.row_meta.len()).rev() {
            if self.live.row_meta[idx].1 == EntryState::Open {
                trailing_open_start = Some(idx);
            } else {
                break;
            }
        }

        let keep_from = match trailing_open_start {
            Some(idx) => self.live.row_meta[idx].0,
            None => match self.live.max_seen_id {
                Some(max_id) => max_id.next(),
                None => SentenceId(0),
            },
        };

        if keep_from > self.live.live_floor {
            self.live.live_floor = keep_from;
        }
        self.retain_rows_from_floor();

        self.live.follow = true;
        self.live.scroll_top = 0;
        self.live.pending_evicted_rows = 0;

        self.live.reply_open = false;
        self.live.reply_generating = false;
        self.next_spinner_tick = None;
        self.live.reply_options.clear();
        self.live.reply_plain_text.clear();
        self.live.reply_plain_is_error = false;
        self.live.reply_plain_is_raw = false;
        self.live.copied_index = None;
        self.live.copied_until = None;
        self.live.lang_panel = None;

        self.live.live_floor
    }

    fn retain_rows_from_floor(&mut self) {
        self.live.history_index.retain_from(self.live.live_floor);
        let mut next_rows = Vec::with_capacity(self.live.rows.len());
        let mut next_meta = Vec::with_capacity(self.live.row_meta.len());
        for (row, meta) in self.live.rows.drain(..).zip(self.live.row_meta.drain(..)) {
            if meta.0 >= self.live.live_floor {
                next_rows.push(row);
                next_meta.push(meta);
            }
        }
        self.live.rows = next_rows;
        self.live.row_meta = next_meta;
    }

    /// Requests a reply suggestion (used by keyboard `r`/`R`/Korean IME alias and global hotkey).
    ///
    /// Returns `Some(UiCommand::RequestReply)` unless a reply is already generating.
    pub fn trigger_reply_request(&self) -> Option<UiCommand> {
        if self.live.reply_generating {
            None
        } else {
            Some(UiCommand::RequestReply)
        }
    }

    /// Returns the primary active [`KeyContext`] in resolution order (`screens-plan` section 2 & A-2).
    #[must_use]
    pub(crate) fn active_key_context(&self) -> KeyContext {
        if self.sessions.rename_input.is_some() {
            return KeyContext::SessionsRename;
        }
        if self.sessions.explorer.is_some() {
            return KeyContext::Explorer;
        }
        if self.live.lang_panel.is_some() {
            return KeyContext::LangPanel;
        }
        match self.active_tab {
            ActiveTab::Settings => match &self.settings.sub_view {
                SettingsSubView::Overview => KeyContext::SettingsOverview,
                SettingsSubView::KeyInput(_) => KeyContext::SettingsKeyInput,
                SettingsSubView::LoadingModels { .. } | SettingsSubView::ModelPicker(_) => {
                    KeyContext::SettingsModelPicker
                }
                SettingsSubView::LangEdit { .. } => KeyContext::SettingsLangEdit,
                SettingsSubView::LoadingDestinations | SettingsSubView::DestinationPicker(_) => {
                    KeyContext::SettingsDestinationPicker
                }
                SettingsSubView::ReviewMenu(_) => KeyContext::SettingsReviewMenu,
                SettingsSubView::LoadingReviewDatabases { .. }
                | SettingsSubView::ReviewDbPicker(_) => KeyContext::SettingsReviewDbPicker,
            },
            ActiveTab::Live => {
                if self.live.reply_generating {
                    KeyContext::LiveReplyGenerating
                } else if self.live.reply_open {
                    KeyContext::LiveReplyOpen
                } else if self.display_mode == DisplayMode::RecordOnly {
                    KeyContext::LiveRecordOnly
                } else {
                    KeyContext::LiveIdle
                }
            }
            ActiveTab::Sessions => KeyContext::Sessions,
            ActiveTab::Player => KeyContext::Player,
        }
    }

    /// Returns the Live [`KeyContext`] used by the narrow frameless footer (ignores active tab).
    #[must_use]
    pub(crate) fn frameless_live_key_context(&self) -> KeyContext {
        if self.live.lang_panel.is_some() {
            KeyContext::LangPanel
        } else if self.live.reply_generating {
            KeyContext::LiveReplyGenerating
        } else if self.live.reply_open {
            KeyContext::LiveReplyOpen
        } else if self.display_mode == DisplayMode::RecordOnly {
            KeyContext::LiveRecordOnly
        } else {
            KeyContext::LiveIdle
        }
    }

    fn perform_global(&mut self, action: Action) -> (bool, TuiAction) {
        match action {
            Action::PrevTab => (self.cycle_tab(false), TuiAction::None),
            Action::NextTab => (self.cycle_tab(true), TuiAction::None),
            Action::ToggleRecording => {
                self.session_alert = None;
                self.lang_alert_active = false;
                self.sessions.pending_trash = None;
                (false, TuiAction::Session(SessionCommand::ToggleRecording))
            }
            Action::CycleMode => {
                self.session_alert = None;
                self.lang_alert_active = false;
                (false, TuiAction::Session(SessionCommand::CycleMode))
            }
            Action::NewSession => {
                self.session_alert = None;
                self.lang_alert_active = false;
                self.sessions.pending_trash = None;
                let keep_from = self.clear_live();
                (
                    true,
                    TuiAction::CommandAndSession(
                        UiCommand::ClearLive { keep_from },
                        SessionCommand::NewSession,
                    ),
                )
            }
            Action::RequestSummary => {
                // L-8: F8 requests a summary, temporarily shows the notes pane for this run
                // (without saving notes_pane), re-engages notes follow, keeps focus unchanged,
                // and switches to Live from Sessions/Playback.
                self.sessions.pending_trash = None;
                let switched = self.active_tab != ActiveTab::Live;
                self.active_tab = ActiveTab::Live;
                let revealed = !self.should_show_notes_pane();
                self.live.notes_pane_temp_shown = true;
                let followed = self.notes_scroll_end();
                (
                    switched || revealed || followed,
                    TuiAction::Command(UiCommand::RequestSummary),
                )
            }
            Action::CycleMic => {
                self.session_alert = None;
                self.lang_alert_active = false;
                (false, TuiAction::Session(SessionCommand::CycleMic))
            }
            Action::Quit => (false, TuiAction::Command(UiCommand::Quit)),
            _ => (false, TuiAction::None),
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

        let primary = self.active_key_context();
        match primary {
            // Inline rename input captures all keys until Enter / Esc (U-6).
            KeyContext::SessionsRename => return self.handle_rename_key(key),
            // File explorer overlay captures all keys until file selected or Esc (U-9).
            KeyContext::Explorer => return self.handle_explorer_key(key),
            // F10 language panel captures all keys except Ctrl+C (U-L1, T-3).
            KeyContext::LangPanel => {
                if let Some(binding) = keymap::lookup(KeyContext::LangPanel, &key) {
                    return crate::screens::live::keys::perform(self, binding.action, now);
                }
                return (false, TuiAction::None);
            }
            // Settings sub-views capture all keys (U-4, U-7).
            KeyContext::SettingsKeyInput
            | KeyContext::SettingsModelPicker
            | KeyContext::SettingsDestinationPicker
            | KeyContext::SettingsReviewMenu
            | KeyContext::SettingsReviewDbPicker
            | KeyContext::SettingsLangEdit => return self.handle_settings_key(key, now),
            // Settings overview ignores unrelated global shortcuts (F2..F10, q) while allowing Tab/Shift+Tab.
            KeyContext::SettingsOverview => {
                if let Some(binding) = keymap::lookup(KeyContext::Global, &key) {
                    if matches!(binding.action, Action::NextTab | Action::PrevTab) {
                        return self.perform_global(binding.action);
                    }
                }
                return self.handle_settings_key(key, now);
            }
            KeyContext::Global
            | KeyContext::LiveIdle
            | KeyContext::LiveRecordOnly
            | KeyContext::LiveReplyOpen
            | KeyContext::LiveReplyGenerating
            | KeyContext::Sessions
            | KeyContext::Player => {}
        }

        // Global keys (U-6): Tab / Shift+Tab, F2, F3, F4, F8, F9, q/Q/Korean IME q-key alias.
        if let Some(binding) = keymap::lookup(KeyContext::Global, &key) {
            return self.perform_global(binding.action);
        }

        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        match primary {
            KeyContext::LiveIdle
            | KeyContext::LiveRecordOnly
            | KeyContext::LiveReplyOpen
            | KeyContext::LiveReplyGenerating => {
                if let Some(binding) = keymap::lookup(primary, &key) {
                    crate::screens::live::keys::perform(self, binding.action, now)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyContext::Sessions => self.handle_sessions_key(key, no_ctrl_alt, now),
            KeyContext::Player => self.handle_player_key(key, no_ctrl_alt),
            _ => (false, TuiAction::None),
        }
    }

    pub(crate) fn current_caption_locale(&self) -> Option<CaptionLocale> {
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

    /// Splits mutable borrows for the active file explorer and the frame hit map.
    pub(crate) fn explorer_and_hit_map_mut(
        &mut self,
    ) -> (Option<&mut AudioFileExplorer>, &mut HitMap) {
        (self.sessions.explorer.as_mut(), &mut self.hit_map)
    }

    /// Scrolls the notes pane to the top (`Home`, `liveui-plan` L-7).
    pub fn notes_scroll_home(&mut self) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = if self.live.notes_follow {
            max_scroll
        } else {
            self.live.notes_scroll_top.min(max_scroll)
        };
        let next_follow = max_scroll == 0;
        let changed = prev_top != 0 || self.live.notes_follow != next_follow;
        self.live.notes_scroll_top = 0;
        self.live.notes_follow = next_follow;
        changed
    }

    /// Scrolls the notes pane to the bottom and re-engages auto-follow.
    pub fn notes_scroll_end(&mut self) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let changed = !self.live.notes_follow || self.live.notes_scroll_top != max_scroll;
        self.live.notes_follow = true;
        self.live.notes_scroll_top = max_scroll;
        changed
    }

    /// Scrolls the notes pane upward by `delta` rows, disengaging auto-follow if moved above bottom.
    pub fn notes_scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = if self.live.notes_follow {
            max_scroll
        } else {
            self.live.notes_scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.live.notes_follow;
        self.live.notes_scroll_top = next_top;
        if next_top < max_scroll {
            self.live.notes_follow = false;
        }
        next_top != prev_top || self.live.notes_follow != was_follow
    }

    /// Scrolls the notes pane downward by `delta` rows, re-engaging auto-follow at bottom.
    pub fn notes_scroll_down(&mut self, delta: usize) -> bool {
        if self.live.notes_follow {
            return false;
        }
        let max_scroll = self
            .live
            .notes_total_lines
            .saturating_sub(self.live.notes_viewport_height);
        let prev_top = self.live.notes_scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.live.notes_scroll_top = next_top;
        if next_top >= max_scroll {
            self.live.notes_follow = true;
        }
        next_top != prev_top || self.live.notes_follow
    }

    pub(crate) fn scroll_up(&mut self, delta: usize) -> bool {
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let prev_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };
        let next_top = prev_top.saturating_sub(delta);
        let was_follow = self.live.follow;
        self.live.scroll_top = next_top;
        if next_top < max_scroll {
            self.live.follow = false;
        }
        next_top != prev_top || self.live.follow != was_follow
    }

    pub(crate) fn scroll_down(&mut self, delta: usize) -> bool {
        if self.live.follow {
            return false;
        }
        let max_scroll = self
            .live
            .last_total_lines
            .saturating_sub(self.live.last_viewport_height);
        let prev_top = self.live.scroll_top.min(max_scroll);
        let next_top = prev_top.saturating_add(delta).min(max_scroll);
        self.live.scroll_top = next_top;
        if next_top >= max_scroll {
            self.live.follow = true;
        }
        next_top != prev_top || self.live.follow
    }
}
