//! Sessions and audio file explorer mouse handlers (`liveui-plan` sections 4.1 & 5.2).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::hit::{HitTarget, MouseInput, WHEEL_STEP};
use crate::state::{ActiveTab, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_sessions(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        match input.target() {
            Some(HitTarget::SessionRow(idx)) => self.mouse_session_row(idx, input, now),
            Some(HitTarget::ExplorerRow(idx)) => self.mouse_explorer_row(idx, input, now),
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_session_row(
        &mut self,
        idx: usize,
        input: MouseInput,
        now: Instant,
    ) -> (bool, TuiAction) {
        if self.active_tab() != ActiveTab::Sessions
            || self.rename_buffer().is_some()
            || self.is_explorer_open()
        {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { .. } => (self.select_session_row(idx), TuiAction::None),
            MouseInput::DoubleClick { .. } => {
                if idx >= self.sessions().len() {
                    return (false, TuiAction::None);
                }
                let sel_changed = self.select_session_row(idx);
                let (act_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || act_changed, action)
            }
            MouseInput::Wheel { down, .. } => self.send_sessions_wheel_keys(down, now),
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_explorer_row(
        &mut self,
        idx: usize,
        input: MouseInput,
        now: Instant,
    ) -> (bool, TuiAction) {
        if !self.is_explorer_open() {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click { .. } => {
                let changed = self.explorer_mut().is_some_and(|exp| exp.select_index(idx));
                (changed, TuiAction::None)
            }
            MouseInput::DoubleClick { .. } => {
                if !self.explorer().is_some_and(|exp| exp.is_valid_index(idx)) {
                    return (false, TuiAction::None);
                }
                let sel_changed = self.explorer_mut().is_some_and(|exp| exp.select_index(idx));
                let (act_changed, action) =
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
                (sel_changed || act_changed, action)
            }
            MouseInput::Wheel { down, .. } => self.send_sessions_wheel_keys(down, now),
            _ => (false, TuiAction::None),
        }
    }

    fn send_sessions_wheel_keys(&mut self, down: bool, now: Instant) -> (bool, TuiAction) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let mut changed = false;
        for _ in 0..WHEEL_STEP {
            let (step_changed, _) = self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now);
            changed |= step_changed;
        }
        (changed, TuiAction::None)
    }
}
