//! Playback screen keyboard handlers.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_session_core::{PlayerStatus, SessionCommand};

use crate::keymap::{Binding, HintCandidates, KeyContext};
use crate::state::{TuiAction, TuiState, PLAYER_SEEK_BIG_STEP_MS, PLAYER_SEEK_STEP_MS};

/// Playback screen binding identifiers (populated by W2 in M1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlayerBinding {}

/// Returns Playback bindings for `ctx` (populated by W2 in M1).
#[must_use]
pub(crate) fn bindings(_ctx: KeyContext) -> &'static [Binding] {
    &[]
}

/// Returns Playback hint candidates for `ctx` (populated by W2 in M1).
#[must_use]
pub(crate) fn hint_candidates(_ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    &[]
}

impl TuiState {
    pub(crate) fn handle_player_key(
        &mut self,
        key: KeyEvent,
        no_ctrl_alt: bool,
    ) -> (bool, TuiAction) {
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
                if self.player.transcript.is_empty() {
                    return (false, TuiAction::None);
                }
                let prev_follow = self.player.follow;
                let prev_sel = self.player.selected;
                if self.player.follow {
                    if let PlayerStatus::Open {
                        current_line: Some(cur),
                        ..
                    } = &self.player.status
                    {
                        self.player.selected = (*cur).min(self.player.transcript.len() - 1);
                    }
                    self.player.follow = false;
                }
                self.player.selected = self.player.selected.saturating_sub(1);
                (
                    self.player.follow != prev_follow || self.player.selected != prev_sel,
                    TuiAction::None,
                )
            }
            KeyCode::Down => {
                if self.player.transcript.is_empty() {
                    return (false, TuiAction::None);
                }
                let prev_follow = self.player.follow;
                let prev_sel = self.player.selected;
                let last = self.player.transcript.len() - 1;
                if self.player.follow {
                    if let PlayerStatus::Open {
                        current_line: Some(cur),
                        ..
                    } = &self.player.status
                    {
                        self.player.selected = (*cur).min(last);
                    }
                    self.player.follow = false;
                }
                self.player.selected = self.player.selected.saturating_add(1).min(last);
                (
                    self.player.follow != prev_follow || self.player.selected != prev_sel,
                    TuiAction::None,
                )
            }
            KeyCode::Enter => {
                if self.player.selected < self.player.transcript.len() {
                    (
                        false,
                        TuiAction::Session(SessionCommand::SeekToLine(self.player.selected)),
                    )
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::End => {
                let prev_follow = self.player.follow;
                let prev_sel = self.player.selected;
                self.player.follow = true;
                if let PlayerStatus::Open {
                    current_line: Some(cur),
                    ..
                } = &self.player.status
                {
                    if !self.player.transcript.is_empty() {
                        self.player.selected = (*cur).min(self.player.transcript.len() - 1);
                    }
                }
                (
                    self.player.follow != prev_follow || self.player.selected != prev_sel,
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

    /// Selects Playback transcript line `idx` if in bounds and disengages auto-follow.
    pub(crate) fn select_player_line(&mut self, idx: usize) -> bool {
        if idx >= self.player.transcript.len() {
            return false;
        }
        let prev_follow = self.player.follow;
        let prev_sel = self.player.selected;
        self.player.follow = false;
        self.player.selected = idx;
        prev_follow != self.player.follow || prev_sel != self.player.selected
    }
}
