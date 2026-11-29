//! Notion review database picker state machine and renderer (`review-plan` R-19, RV-10).

use ratatui::crossterm::event::KeyEvent;
use rtt_core::ReviewDatabase;

use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::REVIEW_DB_INVALID_REASON;

/// Side effect returned by [`ReviewDbPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewDbPickerAction {
    /// No backend command needed.
    None,
    /// Persist the selected Notion review database (and optionally enable review afterwards).
    Select {
        /// Selected Notion database identifier.
        id: String,
        /// Selected Notion database display title.
        title: String,
        /// `true` when turning review from Off to On after selecting a database.
        enable_after_select: bool,
    },
    /// User pressed `Esc` to close the picker.
    Cancel,
}

/// Pure state for the Notion review database picker (`review-plan` R-19, RV-10).
///
/// Databases where `valid == false` are shown dimmed and cannot be selected by keyboard or mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDbPickerState {
    items: Vec<ReviewDatabase>,
    problems: Vec<String>,
    dropdown_items: Vec<DropdownItem>,
    dropdown_footer: Vec<(String, bool)>,
    selected: Option<usize>,
    scroll_top: usize,
    viewport_height: usize,
    scroll_pinned: bool,
    enable_after_select: bool,
}

impl ReviewDbPickerState {
    /// Creates a new Notion review database picker, preselecting `current_db_id` if valid or the
    /// first valid candidate otherwise.
    #[must_use]
    pub fn new(
        items: Vec<ReviewDatabase>,
        problems: Vec<String>,
        current_db_id: Option<&str>,
        enable_after_select: bool,
    ) -> Self {
        let selected = current_db_id
            .and_then(|cur| items.iter().position(|db| db.valid && db.id == cur))
            .or_else(|| items.iter().position(|db| db.valid));
        let dropdown_items: Vec<DropdownItem> = items
            .iter()
            .map(|db| {
                let label = if db.title.trim().is_empty() {
                    db.id.clone()
                } else {
                    db.title.clone()
                };
                DropdownItem::with_detail(label, String::new(), db.valid)
            })
            .collect();
        let mut dropdown_footer = Vec::new();
        if items.iter().any(|db| !db.valid) {
            dropdown_footer.push((REVIEW_DB_INVALID_REASON.to_string(), false));
        }
        for problem in &problems {
            dropdown_footer.push((problem.clone(), false));
        }
        Self {
            items,
            problems,
            dropdown_items,
            dropdown_footer,
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
            enable_after_select,
        }
    }

    /// Returns the pre-built dropdown items (zero per-frame allocations).
    #[must_use]
    pub(crate) fn dropdown_items(&self) -> &[DropdownItem] {
        &self.dropdown_items
    }

    /// Returns the pre-built muted RV-10 / discovery problem footer lines.
    #[must_use]
    pub(crate) fn dropdown_footer(&self) -> &[(String, bool)] {
        &self.dropdown_footer
    }

    /// Returns the current vertical scroll offset.
    /// Returns the topmost visible row index in the review database picker list.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// Returns all discovered Notion databases (both valid and dimmed invalid entries).
    #[must_use]
    pub fn items(&self) -> &[ReviewDatabase] {
        &self.items
    }

    /// Returns the currently highlighted valid database index, or `None` when none are valid.
    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns `true` when at least one listed database lacks the required `Status` values.
    #[must_use]
    pub fn has_invalid_items(&self) -> bool {
        self.items.iter().any(|db| !db.valid)
    }

    /// Returns `true` when the last scrollbar drag landed on a page with no valid database.
    pub(crate) fn is_scroll_pinned(&self) -> bool {
        self.scroll_pinned
    }

    /// Moves `scroll_top` to `target_top` from a scrollbar drag and keeps `selected` on a valid
    /// database inside the visible window when possible (`sbdrag-plan` SB-2, SB-7).
    pub(crate) fn scroll_to_top(&mut self, target_top: usize, viewport_height: usize) -> bool {
        let total = self.items.len();
        if viewport_height == 0 || total <= viewport_height {
            return false;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        let next_top = target_top.min(max_scroll);
        let prev_top = self.scroll_top;
        let prev_sel = self.selected;
        self.scroll_top = next_top;
        let win_end = next_top.saturating_add(viewport_height).min(total);
        if let Some(sel) = self.selected {
            if sel < next_top {
                if let Some(idx) = (next_top..win_end).find(|&i| self.items[i].valid) {
                    self.selected = Some(idx);
                    self.scroll_pinned = false;
                } else {
                    self.scroll_pinned = true;
                }
            } else if sel >= win_end {
                if let Some(idx) = (next_top..win_end).rev().find(|&i| self.items[i].valid) {
                    self.selected = Some(idx);
                    self.scroll_pinned = false;
                } else {
                    self.scroll_pinned = true;
                }
            } else {
                self.scroll_pinned = false;
            }
        } else {
            self.scroll_pinned = false;
        }
        self.scroll_top != prev_top || self.selected != prev_sel
    }

    /// Selects database row `index` only if it is within bounds and `valid == true`.
    pub fn select_row(&mut self, index: usize) -> bool {
        if !self.items.get(index).is_some_and(|db| db.valid) {
            return false;
        }
        self.scroll_pinned = false;
        if self.selected == Some(index) {
            return false;
        }
        self.selected = Some(index);
        true
    }

    /// Synchronizes scroll offset so `self.selected` (when present) stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize) -> usize {
        self.viewport_height = viewport_height;
        let total = self.items.len();
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if !self.scroll_pinned {
            if let Some(sel) = self.selected {
                if sel < self.scroll_top {
                    self.scroll_top = sel;
                } else if sel >= self.scroll_top.saturating_add(viewport_height) {
                    self.scroll_top = sel.saturating_add(1).saturating_sub(viewport_height);
                }
            }
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    fn valid_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, db)| db.valid.then_some(i))
            .collect()
    }

    /// Handles a key press inside the Notion review database picker (never selects invalid rows).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ReviewDbPickerAction) {
        if let Some(binding) = keymap::lookup(KeyContext::SettingsReviewDbPicker, &key) {
            if let Action::Settings(action) = binding.action {
                return self.perform_action(action);
            }
        }
        (false, ReviewDbPickerAction::None)
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on the Notion review database picker state.
    pub(crate) fn perform_action(
        &mut self,
        action: SettingsAction,
    ) -> (bool, ReviewDbPickerAction) {
        if action == SettingsAction::Cancel {
            return (true, ReviewDbPickerAction::Cancel);
        }
        self.scroll_pinned = false;

        let valid = self.valid_indices();
        if valid.is_empty() {
            return (false, ReviewDbPickerAction::None);
        }
        let cur_pos = self
            .selected
            .and_then(|sel| valid.iter().position(|&idx| idx == sel))
            .unwrap_or(0);

        match action {
            SettingsAction::MoveUp => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos - 1]);
                (true, ReviewDbPickerAction::None)
            }
            SettingsAction::MoveDown => {
                if cur_pos + 1 >= valid.len() {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos + 1]);
                (true, ReviewDbPickerAction::None)
            }
            SettingsAction::PageUp => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = Some(valid[cur_pos.saturating_sub(step)]);
                (true, ReviewDbPickerAction::None)
            }
            SettingsAction::PageDown => {
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next_pos = cur_pos.saturating_add(step).min(valid.len() - 1);
                let changed = next_pos != cur_pos;
                self.selected = Some(valid[next_pos]);
                (changed, ReviewDbPickerAction::None)
            }
            SettingsAction::First => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[0]);
                (true, ReviewDbPickerAction::None)
            }
            SettingsAction::Last => {
                let last = valid.len() - 1;
                if cur_pos == last {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[last]);
                (true, ReviewDbPickerAction::None)
            }
            SettingsAction::Confirm => {
                let Some(idx) = self.selected else {
                    return (false, ReviewDbPickerAction::None);
                };
                let Some(db) = self.items.get(idx).filter(|db| db.valid) else {
                    return (false, ReviewDbPickerAction::None);
                };
                let title = if db.title.trim().is_empty() {
                    db.id.clone()
                } else {
                    db.title.clone()
                };
                (
                    true,
                    ReviewDbPickerAction::Select {
                        id: db.id.clone(),
                        title,
                        enable_after_select: self.enable_after_select,
                    },
                )
            }
            _ => (false, ReviewDbPickerAction::None),
        }
    }
}
