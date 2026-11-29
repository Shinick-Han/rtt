//! Playback screen keymap tables and keyboard handlers (`screens-plan` 4.1 & 5.2).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use rtt_session_core::{PlayerStatus, SessionCommand};

use crate::keymap::{
    self, Action, Binding, BindingId, HintCandidates, HintItem, KeyContext, KeyMatch, ModMatch,
    ScrollStep,
};
use crate::state::{TuiAction, TuiState, PLAYER_SEEK_BIG_STEP_MS, PLAYER_SEEK_STEP_MS};

/// Playback screen binding identifiers (`screens-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlayerBinding {
    PlayPause,
    SeekBack,
    SeekBackBig,
    SeekForward,
    SeekForwardBig,
    MoveUp,
    MoveDown,
    Jump,
    FollowEnd,
    Close,
}

const B_PLAY_PAUSE: BindingId = BindingId::Player(PlayerBinding::PlayPause);
const B_SEEK_BACK: BindingId = BindingId::Player(PlayerBinding::SeekBack);
const B_SEEK_FORWARD: BindingId = BindingId::Player(PlayerBinding::SeekForward);
const B_JUMP: BindingId = BindingId::Player(PlayerBinding::Jump);
const B_CLOSE: BindingId = BindingId::Player(PlayerBinding::Close);

/// Bindings active in [`KeyContext::Player`].
const PLAYER_BINDINGS: &[Binding] = &[
    Binding {
        id: B_PLAY_PAUSE,
        keys: &[KeyMatch::new(KeyCode::Char(' '), ModMatch::NoCtrlAlt)],
        hint_key: "Space",
        hint_label: " Play",
        clickable: true,
        action: Action::PlayPause,
    },
    Binding {
        id: B_SEEK_BACK,
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAltNoShift)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::SeekBy(-PLAYER_SEEK_STEP_MS),
    },
    Binding {
        id: BindingId::Player(PlayerBinding::SeekBackBig),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::ShiftNoCtrlAlt)],
        hint_key: "Shift+←",
        hint_label: "",
        clickable: true,
        action: Action::SeekBy(-PLAYER_SEEK_BIG_STEP_MS),
    },
    Binding {
        id: B_SEEK_FORWARD,
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAltNoShift)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::SeekBy(PLAYER_SEEK_STEP_MS),
    },
    Binding {
        id: BindingId::Player(PlayerBinding::SeekForwardBig),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::ShiftNoCtrlAlt)],
        hint_key: "Shift+→",
        hint_label: "",
        clickable: true,
        action: Action::SeekBy(PLAYER_SEEK_BIG_STEP_MS),
    },
    Binding {
        id: BindingId::Player(PlayerBinding::MoveUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Player(PlayerBinding::MoveDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Line),
    },
    Binding {
        id: B_JUMP,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Jump",
        clickable: true,
        action: Action::PlayerJump,
    },
    Binding {
        id: BindingId::Player(PlayerBinding::FollowEnd),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::End,
    },
    Binding {
        id: B_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::ClosePlayer,
    },
];

const PLAYER_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_PLAY_PAUSE),
        HintItem::Sep,
        HintItem::KeyOnly(B_SEEK_BACK),
        HintItem::KeyOnly(B_SEEK_FORWARD),
        HintItem::Text(" Seek"),
        HintItem::Sep,
        HintItem::Full(B_JUMP),
        HintItem::Sep,
        HintItem::Full(B_CLOSE),
    ],
    &[
        HintItem::Full(B_PLAY_PAUSE),
        HintItem::Sep,
        HintItem::KeyOnly(B_SEEK_BACK),
        HintItem::KeyOnly(B_SEEK_FORWARD),
        HintItem::Sep,
        HintItem::Full(B_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_PLAY_PAUSE),
        HintItem::Sep,
        HintItem::KeyOnly(B_CLOSE),
    ],
];

/// Returns Playback bindings for `ctx`.
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::Player => PLAYER_BINDINGS,
        _ => &[],
    }
}

/// Returns Playback hint candidates for `ctx`.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::Player => PLAYER_HINTS,
        _ => &[],
    }
}

/// Performs a Playback-screen [`Action`] on `state` (`screens-plan` 4.2 A-1).
pub(crate) fn perform(state: &mut TuiState, action: Action, _now: Instant) -> (bool, TuiAction) {
    match action {
        Action::PlayPause => {
            state.session_alert = None;
            (false, TuiAction::Session(SessionCommand::PlayPause))
        }
        Action::SeekBy(delta) => (false, TuiAction::Session(SessionCommand::SeekBy(delta))),
        Action::ScrollUp(ScrollStep::Line) => {
            if state.player.transcript.is_empty() {
                return (false, TuiAction::None);
            }
            let prev_follow = state.player.follow;
            let prev_sel = state.player.selected;
            let last = state.player.transcript.len() - 1;
            if state.player.follow {
                if let PlayerStatus::Open {
                    current_line: Some(cur),
                    ..
                } = &state.player.status
                {
                    state.player.selected = (*cur).min(last);
                }
                state.player.follow = false;
            } else if state.player.scroll_pinned {
                state.player.selected = state.player.top_visible_item.min(last);
            }
            state.player.scroll_pinned = false;
            state.player.selected = state.player.selected.saturating_sub(1);
            (
                state.player.follow != prev_follow || state.player.selected != prev_sel,
                TuiAction::None,
            )
        }
        Action::ScrollDown(ScrollStep::Line) => {
            if state.player.transcript.is_empty() {
                return (false, TuiAction::None);
            }
            let prev_follow = state.player.follow;
            let prev_sel = state.player.selected;
            let last = state.player.transcript.len() - 1;
            if state.player.follow {
                if let PlayerStatus::Open {
                    current_line: Some(cur),
                    ..
                } = &state.player.status
                {
                    state.player.selected = (*cur).min(last);
                }
                state.player.follow = false;
            } else if state.player.scroll_pinned {
                state.player.selected = state.player.top_visible_item.min(last);
            }
            state.player.scroll_pinned = false;
            state.player.selected = state.player.selected.saturating_add(1).min(last);
            (
                state.player.follow != prev_follow || state.player.selected != prev_sel,
                TuiAction::None,
            )
        }
        Action::PlayerJump => {
            if state.player.selected < state.player.transcript.len() {
                (
                    false,
                    TuiAction::Session(SessionCommand::SeekToLine(state.player.selected)),
                )
            } else {
                (false, TuiAction::None)
            }
        }
        Action::End => {
            let prev_follow = state.player.follow;
            let prev_sel = state.player.selected;
            let was_pinned = state.player.scroll_pinned;
            state.player.follow = true;
            state.player.scroll_pinned = false;
            if let PlayerStatus::Open {
                current_line: Some(cur),
                ..
            } = &state.player.status
            {
                if !state.player.transcript.is_empty() {
                    state.player.selected = (*cur).min(state.player.transcript.len() - 1);
                }
            }
            (
                state.player.follow != prev_follow
                    || state.player.selected != prev_sel
                    || was_pinned,
                TuiAction::None,
            )
        }
        Action::ClosePlayer => {
            state.session_alert = None;
            (false, TuiAction::Session(SessionCommand::ClosePlayer))
        }
        _ => (false, TuiAction::None),
    }
}

impl TuiState {
    pub(crate) fn handle_player_key(
        &mut self,
        key: KeyEvent,
        _no_ctrl_alt: bool,
    ) -> (bool, TuiAction) {
        if let Some(binding) = keymap::lookup(KeyContext::Player, &key) {
            perform(self, binding.action, Instant::now())
        } else {
            (false, TuiAction::None)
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
        self.player.scroll_pinned = false;
        self.player.selected = idx;
        prev_follow != self.player.follow || prev_sel != self.player.selected
    }
}
