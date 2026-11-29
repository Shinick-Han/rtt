//! Live-tab mouse handlers (`liveui-plan` sections 4.1, 5.2, M-3).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::hit::{HitTarget, MouseInput, WHEEL_STEP};
use crate::state::{LangPanelRow, LiveFocus, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_live(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        match input {
            MouseInput::Click {
                target: HitTarget::LivePane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::LivePane,
                ..
            } => (self.set_live_focus(LiveFocus::Translation), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::NotesPane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::NotesPane,
                ..
            } => (self.set_live_focus(LiveFocus::Notes), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::SayPane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SayPane,
                ..
            } => (self.set_live_focus(LiveFocus::Say), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::SayEntry(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SayEntry(idx),
                ..
            } => {
                if let Some(text) = self.live.say.copy_entry(idx, now) {
                    (true, TuiAction::CopyToClipboard(text))
                } else {
                    (self.set_live_focus(LiveFocus::Say), TuiAction::None)
                }
            }

            MouseInput::Wheel {
                target: HitTarget::SayPane | HitTarget::SayEntry(_),
                down,
            } => {
                // Scroll Say entry list under pointer without changing focus.
                let changed = if down {
                    self.say_scroll_down(WHEEL_STEP)
                } else {
                    self.say_scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }

            MouseInput::Wheel {
                target: HitTarget::LivePane,
                down,
            } => {
                // M-3: scroll pane under pointer without changing focus.
                let changed = if down {
                    self.scroll_down(WHEEL_STEP)
                } else {
                    self.scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }

            MouseInput::Wheel {
                target: HitTarget::NotesPane,
                down,
            } => {
                // M-3: scroll notes pane under pointer without changing focus.
                let changed = if down {
                    self.notes_scroll_down(WHEEL_STEP)
                } else {
                    self.notes_scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }

            MouseInput::Click {
                target: HitTarget::ReplyOption(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::ReplyOption(idx),
                ..
            } => {
                let Some(ch) = ['1', '2', '3'].get(idx).copied() else {
                    return (false, TuiAction::None);
                };
                self.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), now)
            }

            MouseInput::Click {
                target: HitTarget::LangPanelRow(row),
                x,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::LangPanelRow(row),
                x,
                ..
            } => {
                let nav_code = match row {
                    LangPanelRow::Caption => KeyCode::Up,
                    LangPanelRow::Target => KeyCode::Down,
                };
                let (moved, _) = self.handle_key(KeyEvent::new(nav_code, KeyModifiers::NONE), now);
                if x >= self.lang_panel_value_x() {
                    // Clicking the value region cycles the value with Right (4.1).
                    let (cycled, action) =
                        self.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), now);
                    (moved || cycled, action)
                } else {
                    (moved, TuiAction::None)
                }
            }

            MouseInput::Wheel {
                target: HitTarget::LangPanelRow(_),
                down,
            } => {
                let code = if down { KeyCode::Down } else { KeyCode::Up };
                self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now)
            }

            _ => (false, TuiAction::None),
        }
    }
}
