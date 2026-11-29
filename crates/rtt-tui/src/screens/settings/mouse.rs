//! Settings-tab mouse handlers (`liveui-plan` sections 4.1 & 5.2, M-1, M-3, M-8).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::hit::{HitTarget, MouseInput, WHEEL_STEP};
use crate::screens::settings::{SettingsRow, SettingsSubView};
use crate::state::{ActiveTab, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_settings(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        if self.active_tab() != ActiveTab::Settings {
            return (false, TuiAction::None);
        }

        match input {
            MouseInput::Click {
                target: HitTarget::SettingsRow(idx),
                ..
            } => {
                if !matches!(self.settings_tab().sub_view, SettingsSubView::Overview) {
                    return (false, TuiAction::None);
                }
                let Some(row) = SettingsRow::from_index(idx) else {
                    return (false, TuiAction::None);
                };
                if self.settings_tab().selected_row != row {
                    let tab = self.settings_tab_mut();
                    tab.selected_row = row;
                    tab.pending_key_remove = None;
                    tab.alert = None;
                    (true, TuiAction::None)
                } else {
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now)
                }
            }
            MouseInput::DoubleClick {
                target: HitTarget::SettingsRow(idx),
                ..
            } => {
                if !matches!(self.settings_tab().sub_view, SettingsSubView::Overview) {
                    return (false, TuiAction::None);
                }
                let Some(row) = SettingsRow::from_index(idx) else {
                    return (false, TuiAction::None);
                };
                if self.settings_tab().selected_row != row {
                    let tab = self.settings_tab_mut();
                    tab.selected_row = row;
                    tab.pending_key_remove = None;
                    tab.alert = None;
                }
                self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now)
            }
            MouseInput::Wheel {
                target: HitTarget::SettingsRow(_),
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
            } => match &mut self.settings_tab_mut().sub_view {
                SettingsSubView::ModelPicker(picker) => (picker.select_row(idx), TuiAction::None),
                SettingsSubView::DestinationPicker(picker) => {
                    (picker.select_row(idx), TuiAction::None)
                }
                SettingsSubView::ReviewMenu(menu) => (menu.select_row(idx), TuiAction::None),
                SettingsSubView::ReviewDbPicker(picker) => {
                    (picker.select_row(idx), TuiAction::None)
                }
                _ => (false, TuiAction::None),
            },
            MouseInput::DoubleClick {
                target: HitTarget::PickerRow(idx),
                ..
            } => {
                let can_activate = match &mut self.settings_tab_mut().sub_view {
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
            MouseInput::Wheel {
                target: HitTarget::PickerRow(_),
                down,
            } => {
                if !matches!(
                    self.settings_tab().sub_view,
                    SettingsSubView::ModelPicker(_)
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

    fn wheel_settings_list(&mut self, down: bool, now: Instant) -> (bool, TuiAction) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        let mut changed = false;
        for _ in 0..WHEEL_STEP {
            let (step_changed, _) = self.handle_key(key, now);
            changed |= step_changed;
        }
        (changed, TuiAction::None)
    }
}
