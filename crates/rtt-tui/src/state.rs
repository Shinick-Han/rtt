//! Pure TUI state machine handling `UiUpdate`, keyboard events, follow/scroll, and timers
//! (docs/tui-plan.md 3.1, 3.3, 3.5).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rtt_core::{ReplyState, SentenceId, StatsSnapshot, UiCommand, UiUpdate};
use rtt_uicommon::format::{
    format_cost_line, format_entry, format_reply_state, format_source_banner, format_status_line,
    FormattedReply, FormattedRow,
};
use rtt_uicommon::history::{HistoryIndex, UpsertAction};
use throbber_widgets_tui::ThrobberState;
use time::UtcOffset;

use crate::theme::Theme;

/// Duration for which `"복사됨"` remains visible after copying a reply (docs/tui-plan.md 3.5).
pub const COPY_FEEDBACK_DURATION: Duration = Duration::from_secs(1);

/// Animation tick interval for the reply-generating spinner (R2-1).
pub const SPINNER_TICK_INTERVAL: Duration = Duration::from_millis(100);

/// Display label shown at the end of a copied reply line.
pub const COPIED_LABEL: &str = "복사됨";

/// Top-level tab shown in the top border of the framed TUI (session-plan.md U-1, U-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    /// Real-time caption, translation, and reply screen.
    #[default]
    Live,
    /// Saved sessions list screen.
    Sessions,
    /// Audio/transcript player screen (visible only while a player session is open).
    Player,
}

impl ActiveTab {
    /// Korean tab label rendered inside the top frame border.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "실시간",
            Self::Sessions => "세션",
            Self::Player => "재생",
        }
    }
}

/// Displayed work mode label shown on the right of the outer status bar (session-plan.md U-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// Captions + translation (`"번역"`).
    #[default]
    Translate,
    /// Captions only (`"전사"`).
    Transcribe,
    /// Audio recording only (`"녹음만"`).
    RecordOnly,
}

impl DisplayMode {
    /// Korean mode label shown on the status bar.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Translate => "번역",
            Self::Transcribe => "전사",
            Self::RecordOnly => "녹음만",
        }
    }
}

/// Active recording indicator displayed on the left of the outer status bar (session-plan.md U-3).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingBadge {
    /// Session display name (e.g. `"회의-1125"`).
    pub name: String,
    /// Elapsed recording time in milliseconds (`HH:MM:SS`).
    pub elapsed_ms: u64,
    /// Three normalized audio level samples in `0.0..=1.0`, rendered as 3 block bars.
    pub level_bars: [f32; 3],
}

const LEVEL_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Formats elapsed milliseconds as `HH:MM:SS` for the status bar recording clock.
#[must_use]
pub fn format_elapsed_hms(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1_000;
    let hours = total_secs / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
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

/// Resolved alert/info line shown directly above the bottom bar (priority matches `rtt-ui`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertLine {
    /// Text content to render.
    pub text: String,
    /// `true` when this alert represents an error (rendered in ANSI red).
    pub is_error: bool,
    /// `true` when this alert contains unparsed raw reply text (allowed to wrap up to 3 lines).
    pub is_raw: bool,
}

/// Side effect produced by [`TuiState::handle_key`] for the outer runner to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiAction {
    /// No external action needed.
    None,
    /// Send a [`UiCommand`] to the runtime pipeline.
    Command(UiCommand),
    /// Copy the selected reply's English text to the system clipboard.
    CopyToClipboard(String),
}

/// In-memory view state for the RTT terminal UI.
#[derive(Debug)]
pub struct TuiState {
    local_offset: UtcOffset,
    theme: Theme,
    active_tab: ActiveTab,
    player_open: bool,
    display_mode: DisplayMode,
    recording_badge: Option<RecordingBadge>,
    history_index: HistoryIndex,
    rows: Vec<FormattedRow>,

    source_banner: String,
    source_banner_error: bool,
    notice_text: String,
    last_stats: StatsSnapshot,
    hotkey_failed: bool,

    reply_open: bool,
    reply_generating: bool,
    reply_options: Vec<(String, String)>,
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
            recording_badge: None,
            history_index: HistoryIndex::new(),
            rows: Vec::new(),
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
        }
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

    /// Returns the ordered list of currently visible tabs (omitting `Player` when closed, U-2).
    #[must_use]
    pub fn visible_tabs(&self) -> &'static [ActiveTab] {
        if self.player_open {
            &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
        } else {
            &[ActiveTab::Live, ActiveTab::Sessions]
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
        let target = tabs[next];
        if target != self.active_tab {
            self.active_tab = target;
            true
        } else {
            false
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

    /// Returns the active recording badge for the status bar, or `None` when idle.
    #[must_use]
    pub fn recording_badge(&self) -> Option<&RecordingBadge> {
        self.recording_badge.as_ref()
    }

    /// Sets or clears the active recording badge shown on the status bar.
    pub fn set_recording_badge(&mut self, badge: Option<RecordingBadge>) {
        self.recording_badge = badge;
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

    /// Returns the currently loaded structured reply `(en, ko)` pairs.
    #[must_use]
    pub fn reply_options(&self) -> &[(String, String)] {
        &self.reply_options
    }

    /// Returns the index of the reply option currently showing `"복사됨"`, if any.
    #[must_use]
    pub fn copied_index(&self) -> Option<usize> {
        self.copied_index
    }

    /// Returns the deadline when the `"복사됨"` indicator expires, if active.
    #[must_use]
    pub fn copied_until(&self) -> Option<Instant> {
        self.copied_until
    }

    /// Returns the earliest active timer deadline (either copy feedback expiry or the reply
    /// generating spinner tick), or `None` when no timer is active.
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<Instant> {
        match (self.copied_until, self.next_spinner_tick) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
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

    /// Returns the formatted cost text for the bottom-left footer (`"오늘 $0.05"`).
    #[must_use]
    pub fn cost_text(&self) -> String {
        format_cost_line(&self.last_stats)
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

    /// Resolves the highest-priority alert/status line above the footer, matching `rtt-ui`:
    /// 1. Source error -> 2. Reply error -> 3. Source warning -> 4. Notice -> 5. Raw reply -> 6. Status fallback.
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
        let status = format_status_line(&self.last_stats, self.hotkey_failed);
        if !status.is_empty() {
            return Some(AlertLine {
                text: status,
                is_error: false,
                is_raw: false,
            });
        }
        None
    }

    /// Applies one [`UiUpdate`] following the same semantics as `rtt-ui`'s `apply_updates`.
    pub fn apply_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::HistoryLoaded(entries) => {
                let start = self.history_index.load(&entries);
                let mut rows = Vec::with_capacity(entries.len().saturating_sub(start));
                let mut seen: HashMap<SentenceId, usize> = HashMap::new();
                for entry in &entries[start..] {
                    let row = format_entry(entry, self.local_offset);
                    if let Some(&pos) = seen.get(&entry.id) {
                        rows[pos] = row;
                    } else {
                        seen.insert(entry.id, rows.len());
                        rows.push(row);
                    }
                }
                self.rows = rows;
                self.follow = true;
                self.pending_evicted_rows = 0;
            }
            UiUpdate::EntryUpsert(entry) => {
                let row = format_entry(&entry, self.local_offset);
                match self.history_index.upsert(entry.id) {
                    UpsertAction::Replaced { index } => {
                        if index < self.rows.len() {
                            self.rows[index] = row;
                        }
                    }
                    UpsertAction::Appended { evicted } => {
                        if evicted > 0 {
                            let drop_n = evicted.min(self.rows.len());
                            self.rows.drain(0..drop_n);
                            if !self.follow {
                                self.pending_evicted_rows =
                                    self.pending_evicted_rows.saturating_add(drop_n);
                            }
                        }
                        self.rows.push(row);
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

    /// Updates scroll geometry metrics computed by the renderer and returns the effective
    /// `scroll_top` offset to draw.
    pub(crate) fn sync_scroll_metrics(
        &mut self,
        total_lines: usize,
        viewport_height: usize,
    ) -> usize {
        self.last_total_lines = total_lines;
        self.last_viewport_height = viewport_height;
        let max_scroll = total_lines.saturating_sub(viewport_height);

        if self.pending_evicted_rows > 0 {
            // Rough adjustment when entries were evicted from the front while scrolled up.
            let approx_evicted_lines = self.pending_evicted_rows.saturating_mul(3);
            self.scroll_top = self.scroll_top.saturating_sub(approx_evicted_lines);
            self.pending_evicted_rows = 0;
        }

        if self.follow || self.scroll_top > max_scroll {
            self.scroll_top = max_scroll;
        }
        self.scroll_top
    }

    /// Advances active timers:
    /// - Expires the 1-second `"복사됨"` feedback indicator when `copied_until` is reached.
    /// - Advances the reply spinner every [`SPINNER_TICK_INTERVAL`] **only** while reply
    ///   generation is in progress (`reply_generating == true`).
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
        if self.reply_generating {
            if let Some(deadline) = self.next_spinner_tick {
                if now >= deadline {
                    self.throbber_state.calc_next();
                    self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                    changed = true;
                }
            } else {
                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            }
        }
        changed
    }

    /// Requests a reply suggestion (used by both keyboard `r`/`R`/`ㄱ` and global hotkey).
    ///
    /// Returns `Some(UiCommand::RequestReply)` unless a reply is already generating.
    pub fn trigger_reply_request(&self) -> Option<UiCommand> {
        if self.reply_generating {
            None
        } else {
            Some(UiCommand::RequestReply)
        }
    }

    /// Handles a keyboard event according to docs/tui-plan.md 3.5.
    ///
    /// Returns `(changed, action)` where `changed` indicates whether the screen needs redrawing.
    pub fn handle_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        let is_scroll_key = matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
        );

        // On Windows, crossterm delivers KeyEventKind::Release as well as Press.
        if is_scroll_key {
            if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                return (false, TuiAction::None);
            }
        } else if key.kind != KeyEventKind::Press {
            return (false, TuiAction::None);
        }

        // Ctrl+C -> Quit (global)
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C'))
        {
            return (false, TuiAction::Command(UiCommand::Quit));
        }

        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        // Global keys (U-6): Tab / Shift+Tab switch screen, q/Q/ㅂ quit.
        match key.code {
            KeyCode::BackTab if no_ctrl_alt => {
                return (self.cycle_tab(false), TuiAction::None);
            }
            KeyCode::Tab if no_ctrl_alt => {
                let forward = !key.modifiers.contains(KeyModifiers::SHIFT);
                return (self.cycle_tab(forward), TuiAction::None);
            }
            KeyCode::Char('q' | 'Q' | 'ㅂ') if no_ctrl_alt => {
                return (false, TuiAction::Command(UiCommand::Quit));
            }
            _ => {}
        }

        // Remaining keys currently belong to the Live screen.
        if self.active_tab != ActiveTab::Live {
            return (false, TuiAction::None);
        }

        match key.code {
            KeyCode::Enter | KeyCode::Char(' ' | 'r' | 'R' | 'ㄱ') if no_ctrl_alt => {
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
            KeyCode::Up => (self.scroll_up(1), TuiAction::None),
            KeyCode::PageUp => {
                let page = self.last_viewport_height.saturating_sub(1).max(1);
                (self.scroll_up(page), TuiAction::None)
            }
            KeyCode::Down => (self.scroll_down(1), TuiAction::None),
            KeyCode::PageDown => {
                let page = self.last_viewport_height.saturating_sub(1).max(1);
                (self.scroll_down(page), TuiAction::None)
            }
            KeyCode::End => {
                let max_scroll = self
                    .last_total_lines
                    .saturating_sub(self.last_viewport_height);
                let changed = !self.follow || self.scroll_top != max_scroll;
                self.follow = true;
                self.scroll_top = max_scroll;
                (changed, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn scroll_up(&mut self, delta: usize) -> bool {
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

    fn scroll_down(&mut self, delta: usize) -> bool {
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
        }
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn sample_reply_output() -> ReplyOutput {
        ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_en: "Target?".to_string(),
                target_ko: "대상?".to_string(),
                replies: vec![
                    ReplyPair {
                        en: "First reply.".to_string(),
                        ko: "첫 번째 답변.".to_string(),
                    },
                    ReplyPair {
                        en: "Second reply.".to_string(),
                        ko: "두 번째 답변.".to_string(),
                    },
                    ReplyPair {
                        en: "Third reply.".to_string(),
                        ko: "세 번째 답변.".to_string(),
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
        assert_eq!(st.cost_text(), "오늘 $0.12");
        assert_eq!(
            st.active_alert().expect("status fallback").text,
            "중간 번역 꺼짐"
        );

        // 4. Notice beats status fallback
        st.apply_update(UiUpdate::Notice("설정 경고".to_string()));
        assert_eq!(st.active_alert().expect("notice").text, "설정 경고");

        // 5. Source warning beats notice; Source error beats reply error
        st.apply_update(UiUpdate::Source(SourceStatus::Starting));
        assert_eq!(
            st.active_alert().expect("source starting").text,
            "라이브 캡션 연결 중…"
        );
        assert!(!st.active_alert().expect("not error").is_error);

        // 6. Reply failed beats source warning
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "최근 자막이 없습니다.".to_string(),
        }));
        let reply_err = st.active_alert().expect("reply err");
        assert_eq!(reply_err.text, "오류: 최근 자막이 없습니다.");
        assert!(reply_err.is_error);

        // Source Unavailable beats reply error
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "없음".to_string(),
        }));
        let src_err = st.active_alert().expect("src err");
        assert!(src_err.text.contains("라이브 캡션을 사용할 수 없습니다"));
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
                message: "실패".to_string(),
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
        assert_eq!(st.visible_tabs(), &[ActiveTab::Live, ActiveTab::Sessions]);

        // Tab cycles Live -> Sessions -> Live when player is closed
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
        assert_eq!(st.active_tab(), ActiveTab::Live);

        // Open player -> 3 tabs visible; Shift+Tab (BackTab) moves backward Live -> Player -> Sessions
        st.set_player_open(true);
        assert_eq!(
            st.visible_tabs(),
            &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
        );
        assert_eq!(
            st.handle_key(press(KeyCode::BackTab), now),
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
}
