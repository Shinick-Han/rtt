//! Settings Review action menu state machine and renderer (`review-plan` R-19, RV-9).

use ratatui::crossterm::event::KeyEvent;
use rtt_core::NotesExport;

use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::REVIEW_CHECK_NOW_LABEL;

/// Selectable entry inside the Settings `Review` action menu (`review-plan` R-19, RV-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMenuItem {
    /// Trigger an immediate background review check (`Check now`).
    CheckNow,
    /// Open the Notion review database picker.
    SelectDatabase {
        /// `true` when replacing an already configured Notion review database.
        already_configured: bool,
    },
    /// Disable automatic meeting brief review (`Off`).
    TurnOff,
}

impl ReviewMenuItem {
    /// English label shown for this entry in the small Review action list.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CheckNow => REVIEW_CHECK_NOW_LABEL,
            Self::SelectDatabase {
                already_configured: false,
            } => "Select database",
            Self::SelectDatabase {
                already_configured: true,
            } => "Change database",
            Self::TurnOff => "Off",
        }
    }
}

/// Side effect returned by [`ReviewMenuState::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMenuAction {
    /// No backend command needed.
    None,
    /// Send [`SettingsCommand::CheckReviews`].
    CheckNow,
    /// Send [`SettingsCommand::ListReviewDatabases`].
    SelectDatabase,
    /// Send [`SettingsCommand::SetReview`] with `false`.
    TurnOff,
    /// User pressed `Esc` to close the menu.
    Cancel,
}

/// Pure state for the small Review action list shown when pressing `Enter` on `Review` while On
/// (`review-plan` R-19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewMenuState {
    items: Vec<ReviewMenuItem>,
    dropdown_items: Vec<DropdownItem>,
    selected: usize,
}

impl ReviewMenuState {
    /// Builds the Review action list for the active [`NotesExport`] target.
    #[must_use]
    pub fn for_export(export: &NotesExport) -> Self {
        let items = match export {
            NotesExport::Off | NotesExport::Obsidian { .. } => {
                vec![ReviewMenuItem::CheckNow, ReviewMenuItem::TurnOff]
            }
            NotesExport::Notion { review_db, .. } => {
                let has_db = review_db.as_deref().is_some_and(|s| !s.trim().is_empty());
                if has_db {
                    vec![
                        ReviewMenuItem::CheckNow,
                        ReviewMenuItem::SelectDatabase {
                            already_configured: true,
                        },
                        ReviewMenuItem::TurnOff,
                    ]
                } else {
                    vec![
                        ReviewMenuItem::SelectDatabase {
                            already_configured: false,
                        },
                        ReviewMenuItem::CheckNow,
                        ReviewMenuItem::TurnOff,
                    ]
                }
            }
        };
        let dropdown_items = items
            .iter()
            .map(|item| DropdownItem::enabled(item.label()))
            .collect();
        Self {
            items,
            dropdown_items,
            selected: 0,
        }
    }

    /// Returns the pre-built dropdown items (zero per-frame allocations).
    #[must_use]
    pub(crate) fn dropdown_items(&self) -> &[DropdownItem] {
        &self.dropdown_items
    }

    /// Returns the menu items in display order.
    #[must_use]
    pub fn items(&self) -> &[ReviewMenuItem] {
        &self.items
    }

    /// Returns the currently highlighted menu index.
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects menu row `index` when within bounds (`liveui-plan` 4.1).
    pub fn select_row(&mut self, index: usize) -> bool {
        if index >= self.items.len() || self.selected == index {
            return false;
        }
        self.selected = index;
        true
    }

    /// Handles a key press inside the small Review menu.
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ReviewMenuAction) {
        if let Some(binding) = keymap::lookup(KeyContext::SettingsReviewMenu, &key) {
            if let Action::Settings(action) = binding.action {
                return self.perform_action(action);
            }
        }
        (false, ReviewMenuAction::None)
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on the Review menu state.
    pub(crate) fn perform_action(&mut self, action: SettingsAction) -> (bool, ReviewMenuAction) {
        if action == SettingsAction::Cancel {
            return (true, ReviewMenuAction::Cancel);
        }

        let len = self.items.len();
        match action {
            SettingsAction::MoveUp => {
                if len == 0 || self.selected == 0 {
                    return (false, ReviewMenuAction::None);
                }
                self.selected -= 1;
                (true, ReviewMenuAction::None)
            }
            SettingsAction::MoveDown => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, ReviewMenuAction::None);
                }
                self.selected += 1;
                (true, ReviewMenuAction::None)
            }
            SettingsAction::PageUp | SettingsAction::First => {
                if self.selected == 0 {
                    return (false, ReviewMenuAction::None);
                }
                self.selected = 0;
                (true, ReviewMenuAction::None)
            }
            SettingsAction::PageDown | SettingsAction::Last => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, ReviewMenuAction::None);
                }
                self.selected = len - 1;
                (true, ReviewMenuAction::None)
            }
            SettingsAction::Confirm => {
                let Some(item) = self.items.get(self.selected).copied() else {
                    return (false, ReviewMenuAction::None);
                };
                let action = match item {
                    ReviewMenuItem::CheckNow => ReviewMenuAction::CheckNow,
                    ReviewMenuItem::SelectDatabase { .. } => ReviewMenuAction::SelectDatabase,
                    ReviewMenuItem::TurnOff => ReviewMenuAction::TurnOff,
                };
                (true, action)
            }
            _ => (false, ReviewMenuAction::None),
        }
    }
}
