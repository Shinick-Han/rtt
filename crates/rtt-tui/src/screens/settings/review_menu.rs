//! Settings Review action menu state machine and renderer (`review-plan` R-19, RV-9).

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use rtt_core::NotesExport;

use crate::hit::{HitMap, HitTarget};
use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::render::{render_settings_subview_hints, StyledSpanLine};
use crate::screens::settings::REVIEW_CHECK_NOW_LABEL;
use crate::theme::Theme;
use crate::wrap::{render_span_line_clipped, truncate_to_width};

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

/// Renders the small Settings `Review` action menu (`Check now` / `Off`) inside `area` (R-19).
pub fn render_review_menu(
    area: Rect,
    menu: &ReviewMenuState,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    let header_y = area.y;
    let clipped_title = truncate_to_width("Review", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let list_h = usize::from(rem_after_header.saturating_sub(hint_rows));
    let list_y = header_y.saturating_add(1);
    let selected = menu.selected();

    for (idx, item) in menu.items().iter().take(list_h).enumerate() {
        let y = list_y.saturating_add(idx as u16);
        let style = if idx == selected { primary_bold } else { body };
        let spans: StyledSpanLine =
            vec![("  ".to_string(), muted), (item.label().to_string(), style)];
        render_span_line_clipped(area.x, y, width, &spans, buf);
        hit_map.push(
            Rect::new(area.x, y, area.width, 1),
            HitTarget::PickerRow(idx),
        );
    }

    if hint_rows > 0 {
        render_settings_subview_hints(
            area.x,
            hint_y,
            width,
            KeyContext::SettingsReviewMenu,
            theme,
            hit_map,
            buf,
        );
    }
}
