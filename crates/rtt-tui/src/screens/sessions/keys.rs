//! Sessions tab, inline rename, and audio file explorer keyboard handlers.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_session_core::SessionCommand;

use crate::explorer::{AudioFileExplorer, ExplorerAction};
use crate::keymap::{Binding, HintCandidates, KeyContext};
use crate::screens::sessions::{PendingTrash, RenameInput};
use crate::state::{TuiAction, TuiState, TRASH_CONFIRM_DURATION};

/// Sessions/rename/explorer binding identifiers (populated by W2 in M1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionsBinding {}

/// Returns Sessions/rename/explorer bindings for `ctx` (populated by W2 in M1).
#[must_use]
pub(crate) fn bindings(_ctx: KeyContext) -> &'static [Binding] {
    &[]
}

/// Returns Sessions/rename/explorer hint candidates for `ctx` (populated by W2 in M1).
#[must_use]
pub(crate) fn hint_candidates(_ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    &[]
}

impl TuiState {
    pub(crate) fn handle_rename_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.sessions.rename_input = None;
                (true, TuiAction::None)
            }
            KeyCode::Enter => {
                if let Some(rename) = self.sessions.rename_input.take() {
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
                if let Some(ref mut rename) = self.sessions.rename_input {
                    let popped = rename.buffer.pop().is_some();
                    return (popped, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Char(ch) if no_ctrl_alt && !ch.is_control() => {
                if let Some(ref mut rename) = self.sessions.rename_input {
                    rename.buffer.push(ch);
                    return (true, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    pub(crate) fn handle_explorer_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let Some(ref mut exp) = self.sessions.explorer else {
            return (false, TuiAction::None);
        };
        let (changed, action) = exp.handle_key(key);
        match action {
            ExplorerAction::None => (changed, TuiAction::None),
            ExplorerAction::Closed => {
                self.sessions.explorer = None;
                (true, TuiAction::None)
            }
            ExplorerAction::Selected(path) => {
                if let Some(parent) = path.parent() {
                    self.sessions.last_open_dir = Some(parent.to_path_buf());
                }
                self.sessions.explorer = None;
                self.session_alert = None;
                (true, TuiAction::Session(SessionCommand::OpenFile(path)))
            }
        }
    }

    pub(crate) fn handle_sessions_key(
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
                self.sessions.pending_trash = None;
                self.session_alert = None;
                let ext_refs: Vec<&str> = self
                    .sessions
                    .supported_extensions
                    .iter()
                    .map(String::as_str)
                    .collect();
                self.sessions.explorer = Some(AudioFileExplorer::open(
                    self.sessions.last_open_dir.as_deref(),
                    &ext_refs,
                ));
                (true, TuiAction::None)
            }
            KeyCode::Esc => {
                if self.sessions.pending_trash.take().is_some() {
                    (true, TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Up => (self.move_session_selection(-1), TuiAction::None),
            KeyCode::Down => (self.move_session_selection(1), TuiAction::None),
            KeyCode::PageUp => {
                let page = self.sessions.viewport_height.saturating_sub(1).max(1) as isize;
                (self.move_session_selection(-page), TuiAction::None)
            }
            KeyCode::PageDown => {
                let page = self.sessions.viewport_height.saturating_sub(1).max(1) as isize;
                (self.move_session_selection(page), TuiAction::None)
            }
            KeyCode::Home => (self.select_session_index(0), TuiAction::None),
            KeyCode::End => {
                let last = self.sessions.items.len().saturating_sub(1);
                (self.select_session_index(last), TuiAction::None)
            }
            KeyCode::Enter => {
                let Some(session) = self.sessions.items.get(self.sessions.selected) else {
                    return (false, TuiAction::None);
                };
                self.sessions.pending_trash = None;
                self.session_alert = None;
                (
                    false,
                    TuiAction::Session(SessionCommand::OpenSession(session.id.clone())),
                )
            }
            KeyCode::F(5) => {
                let Some(session) = self.sessions.items.get(self.sessions.selected) else {
                    return (false, TuiAction::None);
                };
                self.sessions.pending_trash = None;
                self.session_alert = None;
                (
                    false,
                    TuiAction::Session(SessionCommand::ContinueSession(session.id.clone())),
                )
            }
            KeyCode::F(6) => {
                let Some(session) = self.sessions.items.get(self.sessions.selected) else {
                    return (false, TuiAction::None);
                };
                self.sessions.pending_trash = None;
                self.sessions.rename_input = Some(RenameInput {
                    id: session.id.clone(),
                    buffer: session.name.clone(),
                });
                (true, TuiAction::None)
            }
            KeyCode::Delete => {
                let Some(session) = self.sessions.items.get(self.sessions.selected) else {
                    return (false, TuiAction::None);
                };
                let target_id = session.id.clone();
                let confirmed = self
                    .sessions
                    .pending_trash
                    .as_ref()
                    .is_some_and(|p| p.id == target_id && now < p.expires_at);
                if confirmed {
                    self.sessions.pending_trash = None;
                    self.session_alert = None;
                    (true, TuiAction::Session(SessionCommand::Trash(target_id)))
                } else {
                    self.sessions.pending_trash = Some(PendingTrash {
                        id: target_id,
                        expires_at: now + TRASH_CONFIRM_DURATION,
                    });
                    (true, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }

    fn move_session_selection(&mut self, delta: isize) -> bool {
        if self.sessions.items.is_empty() {
            return false;
        }
        let max_idx = self.sessions.items.len() - 1;
        let next = if delta >= 0 {
            self.sessions
                .selected
                .saturating_add(delta as usize)
                .min(max_idx)
        } else {
            self.sessions.selected.saturating_sub(delta.unsigned_abs())
        };
        self.select_session_index(next)
    }

    fn select_session_index(&mut self, target: usize) -> bool {
        if self.sessions.items.is_empty() {
            return false;
        }
        let clamped = target.min(self.sessions.items.len() - 1);
        let cleared_trash = self.sessions.pending_trash.take().is_some();
        let moved = clamped != self.sessions.selected;
        self.sessions.selected = clamped;
        moved || cleared_trash
    }

    /// Selects Sessions row `idx` if in bounds, clearing any pending trash confirmation.
    pub(crate) fn select_session_row(&mut self, idx: usize) -> bool {
        if idx >= self.sessions.items.len() {
            return false;
        }
        self.select_session_index(idx)
    }
}
