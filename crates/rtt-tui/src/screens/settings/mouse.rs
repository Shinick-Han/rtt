//! Settings popup and dropdown mouse handlers (`liveui-plan` 4.1, `setpop-plan` 3.1 & 3.3,
//! `sbdrag-plan` SB-1..7).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::chrome::scrollbar_scroll_top;
use crate::hit::{HitTarget, MouseInput, ScrollTarget, WHEEL_STEP};
use crate::screens::settings::{SettingsRow, SettingsSubView};
use crate::state::{TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_settings(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        if !self.is_settings_open() {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::ScrollbarDragStart {
                target: target @ (ScrollTarget::SettingsPopup | ScrollTarget::SettingsList),
                y,
            } => {
                self.settings_tab_mut().active_scrollbar_drag = Some(target);
                self.drag_settings_scrollbar(target, y)
            }
            MouseInput::ScrollbarDragMove { y } => {
                let Some(target) = self.settings_tab().active_scrollbar_drag else {
                    return (false, TuiAction::None);
                };
                self.drag_settings_scrollbar(target, y)
            }
            MouseInput::ScrollbarDragEnd => {
                self.settings_tab_mut().active_scrollbar_drag = None;
                (false, TuiAction::None)
            }
            MouseInput::Click {
                target: HitTarget::SettingsBackdrop,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SettingsBackdrop,
                ..
            } => {
                self.settings_tab_mut().active_scrollbar_drag = None;
                let cmd = self.close_settings();
                (true, cmd.map_or(TuiAction::None, TuiAction::Settings))
            }
            MouseInput::Click {
                target: HitTarget::SettingsDropdownBackdrop,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SettingsDropdownBackdrop,
                ..
            } => {
                self.settings_tab_mut().active_scrollbar_drag = None;
                self.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), now)
            }
            MouseInput::Click {
                target: HitTarget::SettingsRow(idx),
                ..
            } => self.mouse_click_settings_row(idx, false, now),
            MouseInput::DoubleClick {
                target: HitTarget::SettingsRow(idx),
                ..
            } => self.mouse_click_settings_row(idx, true, now),
            MouseInput::Wheel {
                target:
                    HitTarget::SettingsRow(_)
                    | HitTarget::SettingsPopup
                    | HitTarget::Scrollbar(ScrollTarget::SettingsPopup),
                down,
            } => {
                if !matches!(self.settings_tab().sub_view, SettingsSubView::Overview) {
                    return (false, TuiAction::None);
                }
                self.wheel_settings_list(down, now)
            }
            MouseInput::Click {
                target: HitTarget::PickerRow(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::PickerRow(idx),
                ..
            } => self.mouse_confirm_picker_row(idx, now),
            MouseInput::Wheel {
                target:
                    HitTarget::PickerRow(_)
                    | HitTarget::CoachPickerTab(_)
                    | HitTarget::SettingsDropdownFrame
                    | HitTarget::Scrollbar(ScrollTarget::SettingsList),
                down,
            } => {
                if !matches!(
                    self.settings_tab().sub_view,
                    SettingsSubView::CoachPicker(_)
                        | SettingsSubView::Dropdown(_)
                        | SettingsSubView::ModelPicker(_)
                        | SettingsSubView::DestinationPicker(_)
                        | SettingsSubView::ReviewMenu(_)
                        | SettingsSubView::ReviewDbPicker(_)
                ) {
                    return (false, TuiAction::None);
                }
                self.wheel_settings_list(down, now)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn drag_settings_scrollbar(&mut self, target: ScrollTarget, y: u16) -> (bool, TuiAction) {
        let tab = self.settings_tab_mut();
        match target {
            ScrollTarget::SettingsPopup => {
                if !matches!(tab.sub_view, SettingsSubView::Overview) {
                    return (false, TuiAction::None);
                }
                let sb = tab.overview_scrollbar;
                if sb.rect.height == 0 || sb.viewport_h == 0 || sb.total <= sb.viewport_h {
                    return (false, TuiAction::None);
                }
                let target_top = scrollbar_scroll_top(sb.rect, sb.total, sb.viewport_h, y);
                let prev = tab.overview_scroll_top;
                tab.overview_scroll_top = target_top;
                tab.overview_scroll_pinned = true;
                (tab.overview_scroll_top != prev, TuiAction::None)
            }
            ScrollTarget::SettingsList => {
                let sb = tab.list_scrollbar;
                if sb.rect.height == 0 || sb.viewport_h == 0 || sb.total <= sb.viewport_h {
                    return (false, TuiAction::None);
                }
                let target_top = scrollbar_scroll_top(sb.rect, sb.total, sb.viewport_h, y);
                let changed = match &mut tab.sub_view {
                    SettingsSubView::Dropdown(dropdown) => {
                        dropdown.scroll_to_top(target_top, sb.viewport_h)
                    }
                    SettingsSubView::CoachPicker(_) => {
                        return self.coach_scroll_to_top(target_top, sb.viewport_h, sb.rect.height);
                    }
                    SettingsSubView::ModelPicker(picker) => {
                        picker.scroll_to_top(target_top, sb.viewport_h)
                    }
                    SettingsSubView::DestinationPicker(picker) => {
                        picker.scroll_to_top(target_top, sb.viewport_h)
                    }
                    SettingsSubView::ReviewDbPicker(picker) => {
                        picker.scroll_to_top(target_top, sb.viewport_h)
                    }
                    _ => false,
                };
                (changed, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_click_settings_row(
        &mut self,
        idx: usize,
        always_activate: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        if !matches!(self.settings_tab().sub_view, SettingsSubView::Overview) {
            return (false, TuiAction::None);
        }
        let Some(row) = SettingsRow::from_index(idx) else {
            return (false, TuiAction::None);
        };
        self.settings_tab_mut().overview_scroll_pinned = false;
        if self.settings_tab().selected_row != row {
            let tab = self.settings_tab_mut();
            tab.selected_row = row;
            tab.pending_key_remove = None;
            tab.alert = None;
            if always_activate {
                self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now)
            } else {
                (true, TuiAction::None)
            }
        } else {
            self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now)
        }
    }

    fn mouse_confirm_picker_row(&mut self, idx: usize, now: Instant) -> (bool, TuiAction) {
        let can_activate = match &mut self.settings_tab_mut().sub_view {
            SettingsSubView::CoachPicker(picker) => picker.select_row(idx),
            SettingsSubView::Dropdown(dropdown) => {
                if !dropdown.items().get(idx).is_some_and(|it| it.enabled) {
                    None
                } else {
                    Some(dropdown.select_row(idx))
                }
            }
            SettingsSubView::ModelPicker(picker) => {
                if picker.is_busy() || idx >= picker.total_filtered_rows() {
                    None
                } else {
                    Some(picker.select_row(idx))
                }
            }
            SettingsSubView::DestinationPicker(picker) => {
                if idx >= picker.items().len() {
                    None
                } else {
                    Some(picker.select_row(idx))
                }
            }
            SettingsSubView::ReviewMenu(menu) => {
                if idx >= menu.items().len() {
                    None
                } else {
                    Some(menu.select_row(idx))
                }
            }
            SettingsSubView::ReviewDbPicker(picker) => {
                if !picker.items().get(idx).is_some_and(|db| db.valid) {
                    None
                } else {
                    Some(picker.select_row(idx))
                }
            }
            _ => None,
        };
        let Some(sel_changed) = can_activate else {
            return (false, TuiAction::None);
        };
        let (enter_changed, action) =
            self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
        (sel_changed || enter_changed, action)
    }

    fn wheel_settings_list(&mut self, down: bool, now: Instant) -> (bool, TuiAction) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        let mut changed = false;
        for _ in 0..WHEEL_STEP {
            let (step_changed, action) = self.handle_key(key, now);
            changed |= step_changed;
            if action != TuiAction::None {
                return (changed, action);
            }
        }
        (changed, TuiAction::None)
    }
}
