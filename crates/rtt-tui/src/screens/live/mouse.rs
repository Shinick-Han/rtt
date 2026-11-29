//! Live-tab mouse handlers (`liveui-plan` sections 4.1, 5.2, M-3).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::hit::{HitTarget, MouseInput, WHEEL_STEP};
use crate::layout::drag_splitter_pct;
use crate::screens::live::ActiveSplitterDrag;
use crate::state::{ActiveTab, LangPanelRow, LiveFocus, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_live(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        if is_splitter_mouse_input(input) {
            return self.mouse_live_splitter(input);
        }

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

    fn mouse_live_splitter(&mut self, input: MouseInput) -> (bool, TuiAction) {
        match input {
            MouseInput::DragStart { splitter, .. } => {
                if self.active_tab == ActiveTab::Live {
                    self.live.active_drag = Some(ActiveSplitterDrag {
                        splitter,
                        moved: false,
                    });
                }
                (false, TuiAction::None)
            }
            MouseInput::DragMove { x, y } => {
                if self.active_tab != ActiveTab::Live {
                    self.live.active_drag = None;
                    return (false, TuiAction::None);
                }
                let Some(drag) = self.live.active_drag else {
                    return (false, TuiAction::None);
                };
                let Some(interior) = self.live.last_live_interior else {
                    return (false, TuiAction::None);
                };
                let flags = self.live_layout_flags();
                let Some(pct) =
                    drag_splitter_pct(drag.splitter, interior, &self.live.pane_sizes, flags, x, y)
                else {
                    return (false, TuiAction::None);
                };
                let changed = self.live.pane_sizes.pct(drag.splitter) != pct
                    || !self.live.pane_sizes.is_custom(drag.splitter);
                if changed {
                    self.live.pane_sizes.set_pct(drag.splitter, pct);
                    if let Some(active) = self.live.active_drag.as_mut() {
                        active.moved = true;
                    }
                }
                (changed, TuiAction::None)
            }
            MouseInput::DragEnd => {
                if let Some(drag) = self.live.active_drag.take() {
                    if drag.moved {
                        self.live.pending_layout_save = Some(self.live.pane_sizes);
                    }
                }
                (false, TuiAction::None)
            }
            MouseInput::DoubleClick {
                target: HitTarget::Splitter(splitter),
                ..
            } => {
                self.live.active_drag = None;
                if self.active_tab != ActiveTab::Live {
                    return (false, TuiAction::None);
                }
                self.live.pane_sizes.reset_splitter(splitter);
                self.live.pending_layout_save = Some(self.live.pane_sizes);
                (true, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }
}

const fn is_splitter_mouse_input(input: MouseInput) -> bool {
    matches!(
        input,
        MouseInput::DragStart { .. }
            | MouseInput::DragMove { .. }
            | MouseInput::DragEnd
            | MouseInput::Click {
                target: HitTarget::Splitter(_),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::Splitter(_),
                ..
            }
            | MouseInput::Wheel {
                target: HitTarget::Splitter(_),
                ..
            }
    )
}
