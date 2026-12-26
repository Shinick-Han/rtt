//! Pure TUI state machine handling `UiUpdate`, `SessionUpdate`, keyboard events, follow/scroll,
//! explorer modal, inline rename, delete confirmation, and timers
//! (docs/tui-plan.md 3.1, 3.3, 3.5; docs/session-plan.md U-1..U-9).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use rtt_core::{
    CaptionLocale, CliAgentKind, CoachTab, Config, Lang, Provider, RangeSummaryState,
    RangeSummaryView, ReviewState, StatsSnapshot, SttBackend, Timestamp, UiCommand,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, Level, MicCaptionsState, MicMode, RecordingStatus,
    SessionCommand, SessionId, SessionUpdate, SettingsCommand, SettingsStatus, WorkMode,
};
use rtt_uicommon::format::{format_cost_line, format_status_line};
use throbber_widgets_tui::ThrobberState;
use time::{OffsetDateTime, UtcOffset};

use crate::hit::{HitMap, HitTarget, MouseInput, MouseTracker, ScrollTarget, WHEEL_STEP};
use crate::key_config::{korean_jamo_for_ascii_letter, RuntimeKeymap};
use crate::keymap::{self, Action, KeyContext};
use crate::screens::live::{coach_panel::CachedCoachTab, LiveScreen};
use crate::screens::player::PlayerScreen;
use crate::screens::range_summary::RangeSummaryUiState;
use crate::screens::sessions::SessionsScreen;
use crate::screens::settings::{SettingsSubView, SettingsTabState};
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

/// One-shot alert text when Translate mode has identical caption and target languages (`tidy-plan` T-1).
const SAME_LANGUAGE_ALERT_TEXT: &str =
    "Caption language and target language are the same, so nothing is translated";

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
/// `liveui-plan` L-1, `setpop-plan` 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    /// Real-time caption, translation, reply, and live notes screen.
    #[default]
    Live,
    /// Saved sessions list screen.
    Sessions,
    /// Audio/transcript player screen (visible only while a player session is open).
    Player,
}

impl ActiveTab {
    /// English tab label rendered inside the top frame border.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Sessions => "Sessions",
            Self::Player => "Playback",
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

/// Focused pane inside the Live tab (`liveui-plan` L-7, `say-plan` 3.4, `notesplit-plan` 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LiveFocus {
    /// Translation and caption history pane.
    #[default]
    Translation,
    /// Embedded live notes (key points) pane.
    Notes,
    /// Embedded live summary sub-pane inside Notes (`notesplit-plan` 3.1).
    Summary,
    /// Embedded Say translation input and list pane.
    Say,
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
    /// Copy the selected reply's or pane selection's text to the system clipboard.
    CopyToClipboard(String),
    /// Read text from the system clipboard and paste it into the active Live Say input
    /// (`Ctrl+V` fallback when the terminal does not emit `Event::Paste`, `keep-plan` 3.5).
    PasteFromClipboard,
    /// Dispatch a [`SessionCommand`] to the single-threaded [`rtt_session_core::SessionBackend`].
    Session(SessionCommand),
    /// Dispatch multiple [`SessionCommand`]s in order (e.g. F10 panel applying both caption and target).
    Sessions(Vec<SessionCommand>),
    /// Dispatch a [`UiCommand`] first and then a [`SessionCommand`] (used by F4, L-3).
    CommandAndSession(UiCommand, SessionCommand),
    /// Dispatch a [`SettingsCommand`] to [`rtt_session_core::SettingsBackend`] (`onboard-plan` U-4).
    Settings(SettingsCommand),
}

/// Whether captions are translated by Soniox itself, so no LLM key is needed for them.
pub(crate) fn soniox_translates(engine: SttBackend, status: &SettingsStatus) -> bool {
    engine == SttBackend::Soniox && status.soniox_native_translate && status.soniox_key.is_some()
}

/// `Speaker voices` setting (M3): the `config.json` value and whether this run uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpeakerVoices {
    /// Saved `speaker_diarization` value, applied on the next launch.
    pub saved: bool,
    /// Whether this run separates speakers (`false` with `--no-diarize`).
    pub running: bool,
    /// Value waiting to be written to `config.json`.
    pub pending_save: Option<bool>,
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
    pub(crate) translate_me: bool,
    /// Saved `speaker_diarization` setting and whether this run uses it (M3).
    pub(crate) speaker_voices: SpeakerVoices,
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

    pub(crate) coach_cache: HashMap<CoachTab, CachedCoachTab>,
    pub(crate) known_seat_tags: HashMap<(CliAgentKind, String), String>,
    pub(crate) last_coach_tab: Option<CoachTab>,
    pub(crate) settings_status: SettingsStatus,
    pub(crate) key_state_known: bool,
    pub(crate) exe_path_display: String,

    pub(crate) mouse_enabled: bool,
    pub(crate) hit_map: HitMap,
    pub(crate) mouse_tracker: MouseTracker,
    pub(crate) keymap: RuntimeKeymap,

    pub(crate) live: LiveScreen,
    pub(crate) sessions: SessionsScreen,
    pub(crate) player: PlayerScreen,
    pub(crate) settings_open: bool,
    pub(crate) settings: SettingsTabState,
    pub(crate) range_summary: Option<RangeSummaryView>,
    pub(crate) range_summary_ui: RangeSummaryUiState,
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
            translate_me: false,
            speaker_voices: SpeakerVoices {
                saved: true,
                running: true,
                pending_save: None,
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
            coach_cache: HashMap::new(),
            known_seat_tags: HashMap::new(),
            last_coach_tab: None,
            settings_status: {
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
            },
            key_state_known: false,
            exe_path_display: String::new(),
            mouse_enabled: true,
            hit_map: HitMap::new(),
            mouse_tracker: MouseTracker::new(),
            keymap: RuntimeKeymap::new_default(),
            live: LiveScreen::new(),
            sessions: SessionsScreen::new(),
            player: PlayerScreen::new(),
            settings_open: false,
            settings: SettingsTabState::new(),
            range_summary: None,
            range_summary_ui: RangeSummaryUiState::default(),
        }
    }

    /// Returns the latest ad-hoc range summary snapshot received from the pipeline (`timeline-plan` C0-3).
    #[must_use]
    pub fn range_summary(&self) -> Option<&RangeSummaryView> {
        self.range_summary.as_ref()
    }

    /// Returns the currently selected range on the bottom Live timeline bar, if any (`timeline-plan` C0-3).
    #[must_use]
    pub const fn timeline_range(&self) -> Option<(Timestamp, Timestamp)> {
        self.live.timeline_range()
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

    /// Returns `true` when the centered Settings popup is open (`setpop-plan` 3.1).
    #[must_use]
    pub fn is_settings_open(&self) -> bool {
        self.settings_open
    }

    /// Opens the centered Settings popup (`setpop-plan` 3.1), preserving the last `selected_row`
    /// and resetting `sub_view` to `Overview`.
    pub fn open_settings(&mut self) -> bool {
        if self.settings_open {
            return false;
        }
        self.settings_open = true;
        self.close_range_summary();
        self.settings.sub_view = SettingsSubView::Overview;
        self.settings.pending_key_remove = None;
        self.settings.alert = None;
        self.live.active_drag = None;
        self.live.lang_panel = None;
        self.live.pending_note_delete = None;
        self.live.selection.clear();
        self.sessions.pending_trash = None;
        true
    }

    /// Closes the Settings popup (`setpop-plan` 3.1), discarding any open sub-view (including
    /// uncommitted key input) and returning `Some(SettingsCommand::Cancel)` if an active backend
    /// settings operation or model picker should be canceled.
    pub fn close_settings(&mut self) -> Option<SettingsCommand> {
        if !self.settings_open {
            return None;
        }
        let needs_cancel = match &self.settings.sub_view {
            SettingsSubView::CoachPicker(_) => self.cancel_pending_request().is_some(),
            SettingsSubView::KeyInput(input) => input.is_busy(),
            SettingsSubView::LoadingModels { .. }
            | SettingsSubView::ModelPicker(_)
            | SettingsSubView::LoadingDestinations
            | SettingsSubView::LoadingReviewDatabases { .. } => true,
            SettingsSubView::Overview
            | SettingsSubView::SonioxKeyInput(_)
            | SettingsSubView::Dropdown(_)
            | SettingsSubView::DestinationPicker(_)
            | SettingsSubView::ReviewMenu(_)
            | SettingsSubView::ReviewDbPicker(_) => false,
        };
        self.settings_open = false;
        self.settings.sub_view = SettingsSubView::Overview;
        self.settings.pending_key_remove = None;
        self.settings.alert = None;
        if !self.live.reply_generating {
            self.next_spinner_tick = None;
        }
        needs_cancel.then_some(SettingsCommand::Cancel)
    }

    pub(crate) fn toggle_settings(&mut self) -> (bool, TuiAction) {
        if self.settings_open {
            let cmd = self.close_settings();
            (true, cmd.map_or(TuiAction::None, TuiAction::Settings))
        } else {
            (self.open_settings(), TuiAction::None)
        }
    }

    /// Returns the ordered list of currently visible tabs (omitting `Player` when closed,
    /// `session-plan` U-2, `liveui-plan` L-1, `setpop-plan` 3.1).
    #[must_use]
    pub fn visible_tabs(&self) -> &'static [ActiveTab] {
        if self.player.open {
            &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
        } else {
            &[ActiveTab::Live, ActiveTab::Sessions]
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
            self.live.active_drag = None;
            self.live.pending_note_delete = None;
            self.live.selection.clear();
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

    /// Returns disjoint mutable references to spinner state, hit map, and active runtime keymap.
    pub(crate) fn render_parts_mut(&mut self) -> (&mut ThrobberState, &mut HitMap, &RuntimeKeymap) {
        (&mut self.throbber_state, &mut self.hit_map, &self.keymap)
    }

    /// Returns disjoint references to the hit map and active runtime keymap.
    pub(crate) fn hit_map_and_keymap_mut(&mut self) -> (&mut HitMap, &RuntimeKeymap) {
        (&mut self.hit_map, &self.keymap)
    }

    /// Returns the startup-resolved [`RuntimeKeymap`].
    #[must_use]
    pub fn keymap(&self) -> &RuntimeKeymap {
        &self.keymap
    }

    /// Replaces the active [`RuntimeKeymap`] (intended for startup wiring and tests).
    pub fn set_keymap(&mut self, keymap: RuntimeKeymap) {
        self.keymap = keymap;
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
            self.live.active_drag = None;
            self.live.selection.dragging = false;
        }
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
        !(self.settings_open
            && matches!(
                self.settings.sub_view,
                SettingsSubView::KeyInput(_) | SettingsSubView::SonioxKeyInput(_)
            ))
    }

    /// Evaluates whether the active modal (if any) permits a mouse interaction on `target` (M-8).
    pub(crate) fn modal_allows_target(&self, target: HitTarget) -> bool {
        if matches!(target, HitTarget::Key(_) | HitTarget::KeyWith(_, _)) {
            return true;
        }
        if self.settings_open {
            return matches!(
                target,
                HitTarget::SettingsRow(_)
                    | HitTarget::PickerRow(_)
                    | HitTarget::CoachPickerTab(_)
                    | HitTarget::SettingsPopup
                    | HitTarget::SettingsBackdrop
                    | HitTarget::SettingsDropdownFrame
                    | HitTarget::SettingsDropdownBackdrop
                    | HitTarget::Scrollbar(
                        ScrollTarget::SettingsPopup | ScrollTarget::SettingsList
                    )
            );
        }
        if self.range_summary_ui.open {
            return matches!(target, HitTarget::Scrollbar(ScrollTarget::RangeSummary));
        }
        if self.sessions.rename_input.is_some() {
            return false;
        }
        if self.sessions.explorer.is_some() {
            return matches!(target, HitTarget::ExplorerRow(_));
        }
        if self.live.coach_panel.is_some() {
            return matches!(
                target,
                HitTarget::CoachPickerRow(_) | HitTarget::CoachPickerTab(_)
            );
        }
        if self.live.save_panel.is_some() {
            return matches!(target, HitTarget::PickerRow(_));
        }
        if self.live.lang_panel.is_some() {
            return matches!(target, HitTarget::LangPanelRow(_));
        }
        if self.live.memo_input.is_some() || self.live.speaker_popup.is_some() {
            return false;
        }
        true
    }

    /// Handles a raw crossterm [`MouseEvent`] against the latest rendered [`HitMap`]
    /// (`liveui-plan` section 5.2, M-1..M-10).
    pub fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) -> (bool, TuiAction) {
        if !self.mouse_enabled {
            return (false, TuiAction::None);
        }
        if let Some(res) = self.try_handle_timeline_mouse(ev) {
            return res;
        }
        let Some(input) = self.mouse_tracker.classify(ev, &self.hit_map, now) else {
            if self.range_summary_ui.open {
                return self.handle_range_summary_untargeted_mouse(ev);
            }
            if !ev
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT)
                && matches!(ev.kind, MouseEventKind::Down(MouseButton::Left))
                && self.clear_selection()
            {
                return (true, TuiAction::None);
            }
            return (false, TuiAction::None);
        };
        if matches!(
            input,
            MouseInput::DragMove { .. }
                | MouseInput::DragEnd
                | MouseInput::SelectMove { .. }
                | MouseInput::SelectEnd
        ) {
            return self.mouse_live(input, now);
        }
        if matches!(
            input,
            MouseInput::ScrollbarDragMove { .. } | MouseInput::ScrollbarDragEnd
        ) {
            return if self.settings_open {
                self.mouse_settings(input, now)
            } else if self.range_summary_ui.open {
                self.mouse_range_summary(input)
            } else {
                match self.active_tab {
                    ActiveTab::Live => self.mouse_live(input, now),
                    ActiveTab::Sessions => self.mouse_sessions(input, now),
                    ActiveTab::Player => self.mouse_player(input, now),
                }
            };
        }
        if let MouseInput::Hover { x, y } = input {
            return (self.handle_timeline_hover(x, y), TuiAction::None);
        }
        let Some(target) = input.target() else {
            return (false, TuiAction::None);
        };

        if !self.modal_allows_target(target) {
            return (false, TuiAction::None);
        }

        let preserves_selection = self.live.save_panel.is_some()
            || self.live.coach_panel.is_some()
            || self.range_summary_ui.open
            || self.is_range_summary_click_target(target);
        let cleared_selection = if matches!(
            input,
            MouseInput::Click { .. } | MouseInput::DoubleClick { .. }
        ) && !preserves_selection
        {
            self.clear_selection()
        } else {
            false
        };

        let (changed, action) = match target {
            HitTarget::Key(code) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now)
                }
                _ => (false, TuiAction::None),
            },
            HitTarget::KeyWith(code, modifiers) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    self.handle_key(KeyEvent::new(code, modifiers), now)
                }
                _ => (false, TuiAction::None),
            },
            HitTarget::Tab(tab) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    (self.select_tab(tab), TuiAction::None)
                }
                _ => (false, TuiAction::None),
            },
            HitTarget::SettingsButton => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => self.toggle_settings(),
                _ => (false, TuiAction::None),
            },
            HitTarget::LivePane if matches!(input, MouseInput::Wheel { down: false, .. }) => {
                self.scroll_up_live(WHEEL_STEP)
            }
            HitTarget::LivePane
            | HitTarget::NotesPane
            | HitTarget::SummaryPane
            | HitTarget::ReplyOption(_)
            | HitTarget::LangPanelRow(_)
            | HitTarget::SayPane
            | HitTarget::SayEntry(_) => self.mouse_live(input, now),
            HitTarget::SessionRow(_) | HitTarget::ExplorerRow(_) => self.mouse_sessions(input, now),
            HitTarget::PlayerLine(_) | HitTarget::PlayerProgress { .. } => {
                self.mouse_player(input, now)
            }
            HitTarget::CoachPickerTab(tab) => match input {
                MouseInput::Click { .. } | MouseInput::DoubleClick { .. } => {
                    self.switch_coach_tab(tab, now)
                }
                MouseInput::Wheel { .. } if self.settings_open => self.mouse_settings(input, now),
                _ => (false, TuiAction::None),
            },
            HitTarget::CoachPickerRow(idx) => self.mouse_coach(idx, input),
            HitTarget::PickerRow(_)
                if !self.settings_open
                    && self.active_tab == ActiveTab::Live
                    && self.live.save_panel.is_some() =>
            {
                self.mouse_live_save(input)
            }
            HitTarget::SettingsRow(_)
            | HitTarget::PickerRow(_)
            | HitTarget::SettingsPopup
            | HitTarget::SettingsBackdrop
            | HitTarget::SettingsDropdownFrame
            | HitTarget::SettingsDropdownBackdrop => self.mouse_settings(input, now),
            HitTarget::Splitter(_) => self.mouse_live(input, now),
            HitTarget::Scrollbar(
                ScrollTarget::Translation
                | ScrollTarget::Keynotes
                | ScrollTarget::Summary
                | ScrollTarget::SayList,
            ) => self.mouse_live(input, now),
            HitTarget::Scrollbar(ScrollTarget::Sessions) => self.mouse_sessions(input, now),
            HitTarget::Scrollbar(ScrollTarget::Player) => self.mouse_player(input, now),
            HitTarget::Scrollbar(ScrollTarget::SettingsPopup | ScrollTarget::SettingsList) => {
                self.mouse_settings(input, now)
            }
            HitTarget::Scrollbar(ScrollTarget::RangeSummary) => self.mouse_range_summary(input),
            HitTarget::Timeline | HitTarget::TimelineMarker | HitTarget::NoteItem(_) => {
                self.mouse_live(input, now)
            }
        };
        (changed || cleared_selection, action)
    }

    fn is_range_summary_click_target(&self, target: HitTarget) -> bool {
        let key = match target {
            HitTarget::Key(code) => KeyEvent::new(code, KeyModifiers::NONE),
            HitTarget::KeyWith(code, mods) => KeyEvent::new(code, mods),
            _ => return false,
        };
        self.keymap
            .lookup(self.background_key_context(), &key)
            .is_some_and(|b| b.action == Action::RangeSummary)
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

    /// Returns whether microphone (`Me`) speech is translated (`speaker.translate_me`, LF-U3).
    #[must_use]
    pub fn translate_me(&self) -> bool {
        self.translate_me
    }

    /// Sets the saved `Speaker voices` setting and whether this run separates speakers (M3).
    pub fn set_speaker_voices(&mut self, saved: bool, running: bool) {
        self.speaker_voices = SpeakerVoices {
            saved,
            running,
            pending_save: None,
        };
    }

    /// Returns the `Speaker voices` setting state (M3).
    #[must_use]
    pub fn speaker_voices(&self) -> SpeakerVoices {
        self.speaker_voices
    }

    /// Flips the saved `Speaker voices` setting and queues it for `config.json` (M3).
    pub(crate) fn toggle_speaker_voices(&mut self) -> bool {
        self.speaker_voices.saved = !self.speaker_voices.saved;
        self.speaker_voices.pending_save = Some(self.speaker_voices.saved);
        true
    }

    /// Takes the queued `Speaker voices` value to write to `config.json` (M3).
    pub fn take_pending_speaker_voices_save(&mut self) -> Option<bool> {
        self.speaker_voices.pending_save.take()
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

    /// Returns the latest notice/error emitted by [`SessionBackend`], if any.
    #[must_use]
    pub fn session_alert(&self) -> Option<&AlertLine> {
        self.session_alert.as_ref()
    }

    /// Returns the earliest active timer deadline (copy feedback expiry, reply/settings spinner tick,
    /// or 3-second trash/key-delete confirmation expiry), or `None` when no timer is active.
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for candidate in [
            self.live.copied_until,
            self.live.say.copied_until,
            self.live.selection.copied_until,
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

    /// Returns the formatted cost text (`"Today $0.05"` or `"Cost unknown"`, U-5).
    #[must_use]
    pub fn cost_text(&self) -> String {
        format_cost_line(&self.last_stats)
    }

    /// Returns the formatted cost / key-missing label for the status bar (U-5).
    #[must_use]
    pub fn status_bar_cost_text(&self) -> String {
        let spends_without_key = self.last_stats.today_usd > 0.0
            || self.last_stats.session_usd > 0.0
            || soniox_translates(self.settings.running_engine, &self.settings_status);
        if !self.has_api_key() && !spends_without_key {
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
    /// Coach save failure, then source, reply and session errors, source warning, save notice,
    /// completed raw reply, notice, session notice, and the status fallback.
    #[must_use]
    pub fn active_alert(&self) -> Option<AlertLine> {
        if let Some(error) = &self.live.coach_error {
            return Some(error.clone());
        }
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
        if let Some(ref alert) = self.live.save_alert {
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
        if let Some(ref alert) = self.live.save_alert {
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

    /// Shows the one-shot same-language alert when Translate mode newly has equal caption and
    /// target languages, or clears it once they differ (`tidy-plan` T-1). Returns `true` if it changed.
    pub(crate) fn refresh_same_language_alert(&mut self, prev_same: bool) -> bool {
        let now_same = self.is_same_language_in_translate();
        if now_same && !prev_same {
            self.session_alert = Some(AlertLine {
                text: SAME_LANGUAGE_ALERT_TEXT.to_string(),
                is_error: false,
                is_raw: false,
            });
            self.lang_alert_active = true;
            true
        } else if !now_same && self.lang_alert_active {
            self.session_alert = None;
            self.lang_alert_active = false;
            true
        } else {
            false
        }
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
            SessionUpdate::TranslateMe(enabled) => {
                let changed = self.translate_me != enabled;
                self.translate_me = enabled;
                changed
            }
            SessionUpdate::Error(text) => self.apply_alert_update(text, true),
        }
    }

    fn apply_mode_update(&mut self, mode: WorkMode) -> bool {
        let prev_same = self.is_same_language_in_translate();
        let next = DisplayMode::from(mode);
        let mut changed = self.display_mode != next;
        self.display_mode = next;
        if self.refresh_same_language_alert(prev_same) {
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
        if self.live.say.expire_copied(now) {
            changed = true;
        }
        if let Some(deadline) = self.live.selection.copied_until {
            if now >= deadline {
                self.live.selection.copied_until = None;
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
        if self.live.reply_generating
            || self.settings.is_busy()
            || self.live.coach_panel.as_ref().is_some_and(|p| p.loading)
            || self.range_summary_needs_spinner()
        {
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

    /// Returns the primary active [`KeyContext`] in resolution order (`screens-plan` section 2 & A-2).
    #[must_use]
    pub(crate) fn active_key_context(&self) -> KeyContext {
        if self.settings_open {
            return match &self.settings.sub_view {
                SettingsSubView::Overview => KeyContext::SettingsOverview,
                SettingsSubView::KeyInput(_) | SettingsSubView::SonioxKeyInput(_) => {
                    KeyContext::SettingsKeyInput
                }
                SettingsSubView::CoachPicker(_) | SettingsSubView::Dropdown(_) => {
                    KeyContext::SettingsDropdown
                }
                SettingsSubView::LoadingModels { .. } | SettingsSubView::ModelPicker(_) => {
                    KeyContext::SettingsModelPicker
                }
                SettingsSubView::LoadingDestinations | SettingsSubView::DestinationPicker(_) => {
                    KeyContext::SettingsDestinationPicker
                }
                SettingsSubView::ReviewMenu(_) => KeyContext::SettingsReviewMenu,
                SettingsSubView::LoadingReviewDatabases { .. }
                | SettingsSubView::ReviewDbPicker(_) => KeyContext::SettingsReviewDbPicker,
            };
        }
        if self.range_summary_ui.open {
            return if matches!(
                self.range_summary.as_ref().map(|v| &v.state),
                Some(RangeSummaryState::Failed(_))
            ) {
                KeyContext::RangeSummaryFailed
            } else {
                KeyContext::RangeSummary
            };
        }
        self.background_key_context()
    }

    /// Returns the [`KeyContext`] of the underlying tab/modal behind the Settings popup.
    #[must_use]
    pub(crate) fn background_key_context(&self) -> KeyContext {
        if self.sessions.rename_input.is_some() {
            return KeyContext::SessionsRename;
        }
        if self.sessions.explorer.is_some() {
            return KeyContext::Explorer;
        }
        if self.live.coach_panel.is_some() {
            return KeyContext::LiveCoachPanel;
        }
        if self.live.save_panel.is_some() {
            return KeyContext::LiveSave;
        }
        if self.live.lang_panel.is_some() {
            return KeyContext::LangPanel;
        }
        match self.active_tab {
            ActiveTab::Live => {
                if self.live.memo_input.is_some() || self.live.speaker_popup.is_some() {
                    KeyContext::LiveMemo
                } else if self.live_focus() == LiveFocus::Say {
                    KeyContext::LiveSay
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
            ActiveTab::Sessions => KeyContext::Sessions,
            ActiveTab::Player => KeyContext::Player,
        }
    }

    /// Returns the Live [`KeyContext`] used by the narrow frameless footer (ignores active tab).
    #[must_use]
    pub(crate) fn frameless_live_key_context(&self) -> KeyContext {
        if self.live.coach_panel.is_some() {
            KeyContext::LiveCoachPanel
        } else if self.live.save_panel.is_some() {
            KeyContext::LiveSave
        } else if self.live.lang_panel.is_some() {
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
            Action::ToggleSettings => self.toggle_settings(),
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
        let primary = self.active_key_context();
        let is_repeat_ok = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Backspace
                | KeyCode::Delete
        ) || (matches!(primary, KeyContext::LiveSay | KeyContext::LiveMemo)
            && matches!(key.code, KeyCode::Char(_)));

        // On Windows, crossterm delivers KeyEventKind::Release as well as Press.
        if is_repeat_ok {
            if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                return (false, TuiAction::None);
            }
        } else if key.kind != KeyEventKind::Press {
            return (false, TuiAction::None);
        }

        if let Some(result) = self.handle_selection_or_clipboard_key(primary, key, now) {
            return result;
        }

        match primary {
            // Live Say pane & inline Memo input: plain char keys type into the input buffer
            // outside keymap bindings, while Global non-char shortcuts and editor keys work normally.
            KeyContext::LiveSay => return self.handle_live_say_key(key, now),
            KeyContext::LiveMemo => return self.handle_live_memo_key(key, now),
            // Inline rename input captures all keys until Enter / Esc (U-6).
            KeyContext::SessionsRename => return self.handle_rename_key(key),
            // File explorer overlay captures all keys until file selected or Esc (U-9).
            KeyContext::Explorer => return self.handle_explorer_key(key),
            KeyContext::LiveCoachPanel => return self.handle_coach_key(key),
            // F10 language panel and Ctrl+S save panel capture all keys except Ctrl+C (U-L1, T-3, keep 3.4).
            KeyContext::LangPanel | KeyContext::LiveSave => {
                if let Some(binding) = keymap::lookup(primary, &key) {
                    return crate::screens::live::keys::perform(self, binding.action, now);
                }
                return (false, TuiAction::None);
            }
            // Settings popup intercepts all keys; unused keys are dropped (never leak to
            // background tabs). Exceptions (`setpop-plan` 3.1):
            // - The `settings` toggle key (default F1) closes the popup unless typing a plain char
            //   inside KeyInput/ModelPicker.
            // - `q` quits unless the popup is in a free-text input (KeyInput/ModelPicker).
            KeyContext::SettingsOverview
            | KeyContext::SettingsKeyInput
            | KeyContext::SettingsModelPicker
            | KeyContext::SettingsDestinationPicker
            | KeyContext::SettingsReviewMenu
            | KeyContext::SettingsReviewDbPicker
            | KeyContext::SettingsDropdown => {
                let is_plain_char = matches!(key.code, KeyCode::Char(_))
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
                if let Some(binding) = self.keymap.lookup(KeyContext::Global, &key) {
                    match binding.action {
                        Action::ToggleSettings
                            if !(self.settings.is_text_input() && is_plain_char) =>
                        {
                            return self.toggle_settings();
                        }
                        Action::Quit if !self.settings.is_text_input() => {
                            return (false, TuiAction::Command(UiCommand::Quit));
                        }
                        _ => {}
                    }
                }
                return self.handle_settings_key(key, now);
            }
            KeyContext::RangeSummary | KeyContext::RangeSummaryFailed => {
                return self.handle_range_summary_key(primary, key, now);
            }
            KeyContext::Global
            | KeyContext::LiveIdle
            | KeyContext::LiveRecordOnly
            | KeyContext::LiveReplyOpen
            | KeyContext::LiveReplyGenerating
            | KeyContext::Sessions
            | KeyContext::Player
            | KeyContext::OnboardingCaptionsMissing
            | KeyContext::OnboardingCaptionsConsent
            | KeyContext::OnboardingCaptionsClosed
            | KeyContext::OnboardingKey
            | KeyContext::OnboardingModel => {}
        }

        // Global keys (U-6): Tab / Shift+Tab, F2, F3, F4, F8, F9, q/Q/Korean IME q-key alias
        // (or their user-configured overrides in RuntimeKeymap).
        if let Some(binding) = self.keymap.lookup(KeyContext::Global, &key) {
            let action = binding.action;
            return self.perform_global(action);
        }

        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        match primary {
            KeyContext::LiveIdle
            | KeyContext::LiveRecordOnly
            | KeyContext::LiveReplyOpen
            | KeyContext::LiveReplyGenerating => {
                self.handle_live_context_key(primary, key, no_ctrl_alt, now)
            }
            KeyContext::Sessions => self.handle_sessions_key(key, no_ctrl_alt, now),
            KeyContext::Player => self.handle_player_key(key, no_ctrl_alt),
            _ => (false, TuiAction::None),
        }
    }

    fn handle_live_say_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        if let KeyCode::Char(ch) = key.code {
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                return self.handle_say_char(ch);
            }
        }
        if let Some(binding) = self.keymap.lookup(KeyContext::Global, &key) {
            let action = binding.action;
            return self.perform_global(action);
        }
        if let Some(binding) = self.keymap.lookup(KeyContext::LiveSay, &key) {
            let action = binding.action;
            return crate::screens::live::keys::perform(self, action, now);
        }
        (false, TuiAction::None)
    }

    fn handle_live_memo_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        if let KeyCode::Char(ch) = key.code {
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                return self.handle_memo_char(ch);
            }
        }
        if let Some(binding) = self.keymap.lookup(KeyContext::Global, &key) {
            let action = binding.action;
            return self.perform_global(action);
        }
        if let Some(binding) = self.keymap.lookup(KeyContext::LiveMemo, &key) {
            let action = binding.action;
            return crate::screens::live::keys::perform(self, action, now);
        }
        (false, TuiAction::None)
    }

    fn handle_live_context_key(
        &mut self,
        primary: KeyContext,
        key: KeyEvent,
        no_ctrl_alt: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        if self.live.pending_note_delete.is_some() {
            if no_ctrl_alt && key.code == KeyCode::Enter {
                return self.confirm_delete_selected_note_item();
            }
            if key.code == KeyCode::Esc {
                return (self.cancel_pending_note_delete(), TuiAction::None);
            }
        }
        if self.live.selected_note_item.is_some() && no_ctrl_alt && key.code == KeyCode::Delete {
            return (self.request_delete_selected_note_item(), TuiAction::None);
        }
        if let Some(binding) = self.keymap.lookup(primary, &key) {
            let action = binding.action;
            if action == Action::OpenLangPanel {
                self.clear_selection();
            }
            crate::screens::live::keys::perform(self, action, now)
        } else if self.live.selected_note_item.is_some()
            && no_ctrl_alt
            && is_ascii_or_jamo_key(key.code, 'e')
        {
            (self.open_memo_edit_for_selected(), TuiAction::None)
        } else {
            (false, TuiAction::None)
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

    fn handle_selection_or_clipboard_key(
        &mut self,
        primary: KeyContext,
        key: KeyEvent,
        now: Instant,
    ) -> Option<(bool, TuiAction)> {
        let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);

        // Ctrl+C (`keep-plan` 3.5):
        // - If a pane selection exists, always copy it first (even in LiveSay).
        // - Without a selection, only free-text input contexts (SettingsKeyInput, LiveSay,
        //   SessionsRename; plus first-run Onboarding in OnboardingState) keep Ctrl+C -> Quit.
        // - All main tabs and non-text overlays/pickers treat Ctrl+C as copy-only.
        if ctrl_only && is_ascii_or_jamo_key(key.code, 'c') {
            if self.live.selection.selection.is_some()
                && !self.settings_open
                && !self.range_summary_ui.open
            {
                return Some(self.copy_active_selection(now));
            }
            if matches!(
                primary,
                KeyContext::SettingsKeyInput
                    | KeyContext::LiveSay
                    | KeyContext::LiveMemo
                    | KeyContext::SessionsRename
            ) {
                return Some((false, TuiAction::Command(UiCommand::Quit)));
            }
            return Some((false, TuiAction::None));
        }

        // Ctrl+V on Live tab: fallback clipboard paste into open Memo input or Say input
        // when terminal does not translate paste to `Event::Paste` (`keep-plan` 3.5, `annot-plan` A-1).
        if ctrl_only
            && is_ascii_or_jamo_key(key.code, 'v')
            && (primary == KeyContext::LiveMemo
                || (matches!(
                    primary,
                    KeyContext::LiveIdle
                        | KeyContext::LiveRecordOnly
                        | KeyContext::LiveReplyOpen
                        | KeyContext::LiveReplyGenerating
                        | KeyContext::LiveSay
                ) && self.is_say_pane_visible()))
        {
            return Some((false, TuiAction::PasteFromClipboard));
        }

        // Esc clears an active pane selection without triggering any other Esc behavior
        // (`keep-plan` 3.5), except when a modal popup (LiveSave, RangeSummary) or inline
        // memo input (LiveMemo) is open.
        if key.code == KeyCode::Esc
            && !matches!(
                primary,
                KeyContext::LiveMemo
                    | KeyContext::LiveSave
                    | KeyContext::LiveCoachPanel
                    | KeyContext::RangeSummary
                    | KeyContext::RangeSummaryFailed
            )
            && !matches!(self.settings.sub_view, SettingsSubView::CoachPicker(_))
            && self.live.selection.selection.is_some()
        {
            self.clear_selection();
            return Some((true, TuiAction::None));
        }

        // Esc cancels pending note delete confirmation or clears a picked note item (`annot-plan` D-1/D-2).
        if key.code == KeyCode::Esc
            && matches!(
                primary,
                KeyContext::LiveIdle
                    | KeyContext::LiveRecordOnly
                    | KeyContext::LiveReplyOpen
                    | KeyContext::LiveReplyGenerating
            )
            && (self.cancel_pending_note_delete() || self.clear_note_item_selection())
        {
            return Some((true, TuiAction::None));
        }

        // Esc closes an open timeline annotation popover (`annot-plan` H-4) or clears a selected
        // range on the bottom Live timeline bar (`timeline-plan` T-6).
        if key.code == KeyCode::Esc
            && matches!(primary, KeyContext::LiveIdle | KeyContext::LiveRecordOnly)
        {
            if self.close_timeline_popover() {
                return Some((true, TuiAction::None));
            }
            if self.clear_timeline_range() {
                return Some((true, TuiAction::None));
            }
        }

        None
    }
}

fn is_ascii_or_jamo_key(code: KeyCode, lower_ascii: char) -> bool {
    match code {
        KeyCode::Char(ch) => {
            ch.eq_ignore_ascii_case(&lower_ascii)
                || korean_jamo_for_ascii_letter(lower_ascii) == Some(ch)
        }
        _ => false,
    }
}
