//! Playback screen (audio transcript viewer and progress bar).

pub(crate) mod keys;
pub(crate) mod mouse;
pub(crate) mod render;
#[cfg(test)]
mod tests;

use rtt_session_core::{PlayerStatus, TranscriptLine};

use crate::state::{ActiveTab, TuiState};

/// Playback screen state (open flag, player status, transcript lines, follow/scroll/selection).
#[derive(Debug)]
pub(crate) struct PlayerScreen {
    pub(crate) open: bool,
    pub(crate) status: PlayerStatus,
    pub(crate) transcript: Vec<TranscriptLine>,
    pub(crate) follow: bool,
    pub(crate) selected: usize,
    pub(crate) scroll_top: usize,
}

impl Default for PlayerScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerScreen {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            status: PlayerStatus::Closed,
            transcript: Vec::new(),
            follow: true,
            selected: 0,
            scroll_top: 0,
        }
    }

    /// Applies `SessionUpdate::Transcript`, clamping selection and syncing follow target.
    pub(crate) fn apply_transcript(&mut self, lines: Vec<TranscriptLine>) -> bool {
        let changed = self.transcript != lines;
        self.transcript = lines;
        if self.transcript.is_empty() {
            self.selected = 0;
            self.scroll_top = 0;
        } else if self.follow {
            if let PlayerStatus::Open {
                current_line: Some(idx),
                ..
            } = &self.status
            {
                self.selected = (*idx).min(self.transcript.len() - 1);
            } else {
                self.selected = self.selected.min(self.transcript.len() - 1);
            }
        } else {
            self.selected = self.selected.min(self.transcript.len() - 1);
        }
        changed
    }

    /// Applies `SessionUpdate::TranscriptUpsert`, updating or inserting and keeping sorted order.
    pub(crate) fn apply_transcript_upsert(&mut self, line: TranscriptLine) -> bool {
        if let Some(existing) = self
            .transcript
            .iter_mut()
            .find(|t| t.sentence == line.sentence)
        {
            if *existing == line {
                return false;
            }
            *existing = line;
        } else {
            self.transcript.push(line);
        }
        self.transcript
            .sort_by_key(|t| (t.pos.part, t.pos.offset_ms, t.sentence));
        if self.selected >= self.transcript.len() && !self.transcript.is_empty() {
            self.selected = self.transcript.len() - 1;
        }
        true
    }
}

impl TuiState {
    /// Applies `SessionUpdate::Player`, updating tab visibility and clearing Sessions modals on open.
    pub(crate) fn apply_player_status(&mut self, status: PlayerStatus) -> bool {
        let was_open = matches!(self.player.status, PlayerStatus::Open { .. });
        let changed = self.player.status != status;
        match &status {
            PlayerStatus::Closed => {
                self.player.open = false;
                self.player.transcript.clear();
                self.player.selected = 0;
                self.player.scroll_top = 0;
                self.player.follow = true;
                if self.active_tab == ActiveTab::Player {
                    self.active_tab = ActiveTab::Sessions;
                }
            }
            PlayerStatus::Open { current_line, .. } => {
                self.player.open = true;
                if !was_open {
                    self.active_tab = ActiveTab::Player;
                    self.player.follow = true;
                    self.player.scroll_top = 0;
                    self.sessions.explorer = None;
                    self.sessions.rename_input = None;
                    self.sessions.pending_trash = None;
                }
                if self.player.follow {
                    if let Some(idx) = current_line {
                        self.player.selected = *idx;
                    }
                }
            }
        }
        self.player.status = status;
        changed || !was_open
    }
}
