//! Sessions and audio file explorer mouse handlers (`liveui-plan` 4.1 & 5.2, `sbdrag-plan` SB-1..6).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::chrome::scrollbar_scroll_top;
use crate::hit::{HitTarget, MouseInput, ScrollTarget, WHEEL_STEP};
use crate::state::{ActiveTab, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_sessions(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        match input {
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Sessions,
                y,
            } => {
                if self.active_tab() != ActiveTab::Sessions
                    || self.rename_buffer().is_some()
                    || self.is_explorer_open()
                {
                    return (false, TuiAction::None);
                }
                self.sessions.scrollbar_dragging = true;
                self.drag_sessions_scrollbar(y)
            }
            MouseInput::ScrollbarDragMove { y } => {
                if !self.sessions.scrollbar_dragging {
                    return (false, TuiAction::None);
                }
                self.drag_sessions_scrollbar(y)
            }
            MouseInput::ScrollbarDragEnd => {
                self.sessions.scrollbar_dragging = false;
                (false, TuiAction::None)
            }
            MouseInput::Wheel {
                target: HitTarget::Scrollbar(ScrollTarget::Sessions),
                down,
            } => {
                if self.active_tab() != ActiveTab::Sessions
                    || self.rename_buffer().is_some()
                    || self.is_explorer_open()
                {
                    return (false, TuiAction::None);
                }
                self.send_sessions_wheel_keys(down, now)
            }
            _ => match input.target() {
                Some(HitTarget::SessionRow(idx)) => self.mouse_session_row(idx, input, now),
                Some(HitTarget::ExplorerRow(idx)) => self.mouse_explorer_row(idx, input, now),
                _ => (false, TuiAction::None),
            },
        }
    }

    fn drag_sessions_scrollbar(&mut self, y: u16) -> (bool, TuiAction) {
        let sb_rect = self.sessions.scrollbar_rect;
        let total = self.sessions.items.len();
        let viewport_h = self.sessions.viewport_height;
        if sb_rect.height == 0 || viewport_h == 0 || total <= viewport_h {
            return (false, TuiAction::None);
        }
        let target_top = scrollbar_scroll_top(sb_rect, total, viewport_h, y);
        let prev_top = self.sessions.scroll_top;
        self.sessions.scroll_top = target_top;
        let sel_changed = if self.sessions.selected < target_top {
            self.select_session_row(target_top)
        } else if self.sessions.selected >= target_top.saturating_add(viewport_h) {
            let bottom = target_top
                .saturating_add(viewport_h)
                .saturating_sub(1)
                .min(total - 1);
            self.select_session_row(bottom)
        } else {
            false
        };
        (
            self.sessions.scroll_top != prev_top || sel_changed,
            TuiAction::None,
        )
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
