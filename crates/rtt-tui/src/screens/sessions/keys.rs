//! Sessions tab, inline rename, and audio file explorer keymap tables and handlers
//! (`screens-plan` 4.1 & 5.2).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_session_core::SessionCommand;

use crate::explorer::{AudioFileExplorer, ExplorerAction};
use crate::keymap::{
    self, Action, Binding, BindingId, HintCandidates, HintItem, KeyContext, KeyMatch, ModMatch,
    ScrollStep,
};
use crate::screens::sessions::{PendingTrash, RenameInput};
use crate::state::{TuiAction, TuiState, TRASH_CONFIRM_DURATION};

/// Sessions, inline rename, and file explorer binding identifiers (`screens-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionsBinding {
    // Sessions list
    Open,
    Resume,
    Rename,
    Delete,
    File,
    CancelTrash,
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    Home,
    End,
    // Inline rename
    RenameConfirm,
    RenameCancel,
    RenameBackspace,
    // Audio file explorer
    ExplorerOpen,
    ExplorerParent,
    ExplorerDrives,
    ExplorerClose,
    ExplorerUp,
    ExplorerDown,
    ExplorerPageUp,
    ExplorerPageDown,
    ExplorerHome,
    ExplorerEnd,
}

const B_SESS_OPEN: BindingId = BindingId::Sessions(SessionsBinding::Open);
const B_SESS_RESUME: BindingId = BindingId::Sessions(SessionsBinding::Resume);
const B_SESS_RENAME: BindingId = BindingId::Sessions(SessionsBinding::Rename);
const B_SESS_DELETE: BindingId = BindingId::Sessions(SessionsBinding::Delete);
const B_SESS_FILE: BindingId = BindingId::Sessions(SessionsBinding::File);

const B_RENAME_CONFIRM: BindingId = BindingId::Sessions(SessionsBinding::RenameConfirm);
const B_RENAME_CANCEL: BindingId = BindingId::Sessions(SessionsBinding::RenameCancel);

const B_EXP_OPEN: BindingId = BindingId::Sessions(SessionsBinding::ExplorerOpen);
const B_EXP_PARENT: BindingId = BindingId::Sessions(SessionsBinding::ExplorerParent);
const B_EXP_DRIVES: BindingId = BindingId::Sessions(SessionsBinding::ExplorerDrives);
const B_EXP_CLOSE: BindingId = BindingId::Sessions(SessionsBinding::ExplorerClose);

/// Bindings active in [`KeyContext::Sessions`].
const SESSIONS_BINDINGS: &[Binding] = &[
    Binding {
        id: B_SESS_FILE,
        keys: &[KeyMatch::new(KeyCode::F(7), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F7",
        hint_label: " File",
        clickable: true,
        action: Action::OpenExplorer,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::CancelTrash),
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt)],
        hint_key: "Esc",
        hint_label: "",
        clickable: true,
        action: Action::CancelPendingTrash,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::MoveUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::MoveDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::PageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::PageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::Home),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Home,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::End),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::End,
    },
    Binding {
        id: B_SESS_OPEN,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Open",
        clickable: true,
        action: Action::OpenSession,
    },
    Binding {
        id: B_SESS_RESUME,
        keys: &[KeyMatch::new(KeyCode::F(5), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F5",
        hint_label: " Resume",
        clickable: true,
        action: Action::ContinueSession,
    },
    Binding {
        id: B_SESS_RENAME,
        keys: &[KeyMatch::new(KeyCode::F(6), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F6",
        hint_label: " Rename",
        clickable: true,
        action: Action::StartRename,
    },
    Binding {
        id: B_SESS_DELETE,
        keys: &[KeyMatch::new(KeyCode::Delete, ModMatch::NoCtrlAlt)],
        hint_key: "Del",
        hint_label: " Delete",
        clickable: true,
        action: Action::TrashSession,
    },
];

/// Bindings active in [`KeyContext::SessionsRename`] (character input remains in code per K-4).
const SESSIONS_RENAME_BINDINGS: &[Binding] = &[
    Binding {
        id: B_RENAME_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::Any)],
        hint_key: "Enter",
        hint_label: " Confirm",
        clickable: true,
        action: Action::RenameConfirm,
    },
    Binding {
        id: B_RENAME_CANCEL,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Cancel",
        clickable: true,
        action: Action::RenameCancel,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::RenameBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::Any)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: false,
        action: Action::RenameBackspace,
    },
];

/// Bindings active in [`KeyContext::Explorer`].
const EXPLORER_BINDINGS: &[Binding] = &[
    Binding {
        id: B_EXP_OPEN,
        keys: &[
            KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt),
        ],
        hint_key: "Enter",
        hint_label: " Open",
        clickable: true,
        action: Action::ExplorerOpen,
    },
    Binding {
        id: B_EXP_PARENT,
        keys: &[
            KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt),
        ],
        hint_key: "←",
        hint_label: " Up",
        clickable: true,
        action: Action::ExplorerParent,
    },
    Binding {
        id: B_EXP_DRIVES,
        keys: &[KeyMatch::new(KeyCode::F(8), ModMatch::NoCtrlAlt)],
        hint_key: "F8",
        hint_label: " Drives",
        clickable: true,
        action: Action::ExplorerDrives,
    },
    Binding {
        id: B_EXP_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::ExplorerClose,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerHome),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Home,
    },
    Binding {
        id: BindingId::Sessions(SessionsBinding::ExplorerEnd),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::End,
    },
];

const SESSIONS_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_SESS_OPEN),
        HintItem::Sep,
        HintItem::Full(B_SESS_RESUME),
        HintItem::Sep,
        HintItem::Full(B_SESS_RENAME),
        HintItem::Sep,
        HintItem::Full(B_SESS_DELETE),
        HintItem::Sep,
        HintItem::Full(B_SESS_FILE),
    ],
    &[
        HintItem::Full(B_SESS_OPEN),
        HintItem::Sep,
        HintItem::Full(B_SESS_RESUME),
        HintItem::Sep,
        HintItem::Full(B_SESS_FILE),
    ],
    &[
        HintItem::KeyOnly(B_SESS_OPEN),
        HintItem::Sep,
        HintItem::Full(B_SESS_FILE),
    ],
];

const SESSIONS_RENAME_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_RENAME_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_RENAME_CANCEL),
    ],
    &[
        HintItem::KeyOnly(B_RENAME_CONFIRM),
        HintItem::Sep,
        HintItem::KeyOnly(B_RENAME_CANCEL),
    ],
];

const EXPLORER_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_EXP_OPEN),
        HintItem::Sep,
        HintItem::Full(B_EXP_PARENT),
        HintItem::Sep,
        HintItem::Full(B_EXP_DRIVES),
        HintItem::Sep,
        HintItem::Full(B_EXP_CLOSE),
    ],
    &[
        HintItem::Full(B_EXP_OPEN),
        HintItem::Sep,
        HintItem::Full(B_EXP_DRIVES),
        HintItem::Sep,
        HintItem::KeyOnly(B_EXP_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_EXP_OPEN),
        HintItem::Sep,
        HintItem::KeyOnly(B_EXP_CLOSE),
    ],
];

/// Returns Sessions/rename/explorer bindings for `ctx`.
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::Sessions => SESSIONS_BINDINGS,
        KeyContext::SessionsRename => SESSIONS_RENAME_BINDINGS,
        KeyContext::Explorer => EXPLORER_BINDINGS,
        _ => &[],
    }
}

/// Returns Sessions/rename/explorer hint candidates for `ctx`.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::Sessions => SESSIONS_HINTS,
        KeyContext::SessionsRename => SESSIONS_RENAME_HINTS,
        KeyContext::Explorer => EXPLORER_HINTS,
        _ => &[],
    }
}

/// Performs a Sessions, Rename, or Explorer [`Action`] on `state` (`screens-plan` 4.2 A-1).
pub(crate) fn perform(state: &mut TuiState, action: Action, now: Instant) -> (bool, TuiAction) {
    match action {
        // Inline rename actions
        Action::RenameCancel => {
            state.sessions.rename_input = None;
            (true, TuiAction::None)
        }
        Action::RenameConfirm => {
            if let Some(rename) = state.sessions.rename_input.take() {
                let trimmed = rename.buffer.trim().to_string();
                if !trimmed.is_empty() {
                    state.session_alert = None;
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
        Action::RenameBackspace => {
            if let Some(ref mut rename) = state.sessions.rename_input {
                let popped = rename.buffer.pop().is_some();
                return (popped, TuiAction::None);
            }
            (false, TuiAction::None)
        }
        // Explorer-specific actions (and shared navigation while explorer is open)
        Action::ExplorerOpen
        | Action::ExplorerParent
        | Action::ExplorerDrives
        | Action::ExplorerClose => state.apply_explorer_action(action),
        Action::ScrollUp(_) | Action::ScrollDown(_) | Action::Home | Action::End
            if state.sessions.explorer.is_some() =>
        {
            state.apply_explorer_action(action)
        }
        // Sessions list actions
        Action::OpenExplorer => {
            state.sessions.pending_trash = None;
            state.session_alert = None;
            let ext_refs: Vec<&str> = state
                .sessions
                .supported_extensions
                .iter()
                .map(String::as_str)
                .collect();
            state.sessions.explorer = Some(AudioFileExplorer::open(
                state.sessions.last_open_dir.as_deref(),
                &ext_refs,
            ));
            (true, TuiAction::None)
        }
        Action::CancelPendingTrash => {
            if state.sessions.pending_trash.take().is_some() {
                (true, TuiAction::None)
            } else {
                (false, TuiAction::None)
            }
        }
        Action::ScrollUp(ScrollStep::Line) => (state.move_session_selection(-1), TuiAction::None),
        Action::ScrollDown(ScrollStep::Line) => (state.move_session_selection(1), TuiAction::None),
        Action::ScrollUp(ScrollStep::Page) => {
            let page = state.sessions.viewport_height.saturating_sub(1).max(1) as isize;
            (state.move_session_selection(-page), TuiAction::None)
        }
        Action::ScrollDown(ScrollStep::Page) => {
            let page = state.sessions.viewport_height.saturating_sub(1).max(1) as isize;
            (state.move_session_selection(page), TuiAction::None)
        }
        Action::Home => (state.select_session_index(0), TuiAction::None),
        Action::End => {
            let last = state.sessions.items.len().saturating_sub(1);
            (state.select_session_index(last), TuiAction::None)
        }
        Action::OpenSession => {
            let Some(session) = state.sessions.items.get(state.sessions.selected) else {
                return (false, TuiAction::None);
            };
            state.sessions.pending_trash = None;
            state.session_alert = None;
            (
                false,
                TuiAction::Session(SessionCommand::OpenSession(session.id.clone())),
            )
        }
        Action::ContinueSession => {
            let Some(session) = state.sessions.items.get(state.sessions.selected) else {
                return (false, TuiAction::None);
            };
            state.sessions.pending_trash = None;
            state.session_alert = None;
            (
                false,
                TuiAction::Session(SessionCommand::ContinueSession(session.id.clone())),
            )
        }
        Action::StartRename => {
            let Some(session) = state.sessions.items.get(state.sessions.selected) else {
                return (false, TuiAction::None);
            };
            state.sessions.pending_trash = None;
            state.sessions.rename_input = Some(RenameInput {
                id: session.id.clone(),
                buffer: session.name.clone(),
            });
            (true, TuiAction::None)
        }
        Action::TrashSession => {
            let Some(session) = state.sessions.items.get(state.sessions.selected) else {
                return (false, TuiAction::None);
            };
            let target_id = session.id.clone();
            let confirmed = state
                .sessions
                .pending_trash
                .as_ref()
                .is_some_and(|p| p.id == target_id && now < p.expires_at);
            if confirmed {
                state.sessions.pending_trash = None;
                state.session_alert = None;
                (true, TuiAction::Session(SessionCommand::Trash(target_id)))
            } else {
                state.sessions.pending_trash = Some(PendingTrash {
                    id: target_id,
                    expires_at: now + TRASH_CONFIRM_DURATION,
                });
                (true, TuiAction::None)
            }
        }
        _ => (false, TuiAction::None),
    }
}

impl TuiState {
    fn apply_explorer_action(&mut self, action: Action) -> (bool, TuiAction) {
        let Some(ref mut exp) = self.sessions.explorer else {
            return (false, TuiAction::None);
        };
        let (changed, exp_action) = exp.perform(action);
        match exp_action {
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

    pub(crate) fn handle_rename_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        if let Some(binding) = keymap::lookup(KeyContext::SessionsRename, &key) {
            return perform(self, binding.action, Instant::now());
        }
        // K-4: free-text character input stays in code rather than the binding table.
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if let KeyCode::Char(ch) = key.code {
            if no_ctrl_alt && !ch.is_control() {
                if let Some(ref mut rename) = self.sessions.rename_input {
                    rename.buffer.push(ch);
                    return (true, TuiAction::None);
                }
            }
        }
        (false, TuiAction::None)
    }

    pub(crate) fn handle_explorer_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        if !AudioFileExplorer::accepts_key_kind(key) {
            return (false, TuiAction::None);
        }
        let Some(binding) = keymap::lookup(KeyContext::Explorer, &key) else {
            return (false, TuiAction::None);
        };
        perform(self, binding.action, Instant::now())
    }

    pub(crate) fn handle_sessions_key(
        &mut self,
        key: KeyEvent,
        _no_ctrl_alt: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        if let Some(binding) = keymap::lookup(KeyContext::Sessions, &key) {
            perform(self, binding.action, now)
        } else {
            (false, TuiAction::None)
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
