//! Notes export destination picker state machine and renderer (`notes-plan` N-U5).

use ratatui::crossterm::event::KeyEvent;
use rtt_core::{Destination, NotesExport};

use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;

/// Side effect returned by [`DestinationPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq)]
pub enum DestinationPickerAction {
    /// No backend command needed.
    None,
    /// Send [`SettingsCommand::SetExport`] for the selected destination.
    Select(NotesExport),
    /// User pressed `Esc` to close the destination picker.
    Cancel,
}

/// Pure state for the Notes `Export to` destination selector (`notes-plan` N-U5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationPickerState {
    items: Vec<Destination>,
    problems: Vec<String>,
    dropdown_items: Vec<DropdownItem>,
    dropdown_footer: Vec<(String, bool)>,
    selected: usize,
    scroll_top: usize,
    viewport_height: usize,
}

impl DestinationPickerState {
    /// Creates a new destination picker prepending `"Off"` above discovered destinations.
    #[must_use]
    pub fn new(discovered: Vec<Destination>, problems: Vec<String>, current: &NotesExport) -> Self {
        let mut items = Vec::with_capacity(discovered.len() + 1);
        items.push(Destination {
            export: NotesExport::Off,
            label: NotesExport::Off.label(),
        });
        for dest in discovered {
            if dest.export != NotesExport::Off {
                items.push(dest);
            }
        }
        let selected = items
            .iter()
            .position(|d| match (&d.export, current) {
                (NotesExport::Notion { parent: a, .. }, NotesExport::Notion { parent: b, .. }) => {
                    a == b
                }
                _ => d.export == *current,
            })
            .unwrap_or(0);
        let dropdown_items = items
            .iter()
            .map(|d| DropdownItem::enabled(d.label.clone()))
            .collect();
        let dropdown_footer = problems.iter().map(|p| (p.clone(), false)).collect();
        Self {
            items,
            problems,
            dropdown_items,
            dropdown_footer,
            selected,
            scroll_top: 0,
            viewport_height: 0,
        }
    }

    /// Returns the pre-built dropdown items (zero per-frame allocations).
    #[must_use]
    pub(crate) fn dropdown_items(&self) -> &[DropdownItem] {
        &self.dropdown_items
    }

    /// Returns the pre-built muted problem footer lines (zero per-frame allocations).
    #[must_use]
    pub(crate) fn dropdown_footer(&self) -> &[(String, bool)] {
        &self.dropdown_footer
    }

    /// Returns the current vertical scroll offset.
    /// Returns the topmost visible row index in the destination picker list.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// Returns the selectable destinations (`Off` first, followed by discovered targets).
    #[must_use]
    pub fn items(&self) -> &[Destination] {
        &self.items
    }

    /// Returns the currently highlighted destination index within [`Self::items`].
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects destination row `index` when within bounds (`liveui-plan` 4.1).
    ///
    /// Returns `true` when the highlighted row changed.
    pub fn select_row(&mut self, index: usize) -> bool {
        if index >= self.items.len() || self.selected == index {
            return false;
        }
        self.selected = index;
        true
    }

    /// Returns the currently highlighted [`NotesExport`] value.
    #[must_use]
    pub fn selected_export(&self) -> NotesExport {
        self.items
            .get(self.selected)
            .map_or(NotesExport::Off, |d| d.export.clone())
    }

    /// Moves `scroll_top` to `target_top` from a scrollbar drag and keeps `selected` inside the
    /// visible window (`sbdrag-plan` SB-2, SB-7).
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
        if self.selected < next_top {
            self.selected = next_top;
        } else if self.selected >= next_top.saturating_add(viewport_height) {
            self.selected = next_top
                .saturating_add(viewport_height)
                .saturating_sub(1)
                .min(total - 1);
        }
        self.scroll_top != prev_top || self.selected != prev_sel
    }

    /// Synchronizes scroll offset so `self.selected` stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize) -> usize {
        self.viewport_height = viewport_height;
        let total = self.items.len();
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        if self.selected >= total {
            self.selected = total - 1;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.selected < self.scroll_top {
            self.scroll_top = self.selected;
        } else if self.selected >= self.scroll_top.saturating_add(viewport_height) {
            self.scroll_top = self
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    /// Handles a key press inside the destination picker (never selects problem lines).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, DestinationPickerAction) {
        if let Some(binding) = keymap::lookup(KeyContext::SettingsDestinationPicker, &key) {
            if let Action::Settings(action) = binding.action {
                return self.perform_action(action);
            }
        }
        (false, DestinationPickerAction::None)
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on the destination picker state.
    pub(crate) fn perform_action(
        &mut self,
        action: SettingsAction,
    ) -> (bool, DestinationPickerAction) {
        if action == SettingsAction::Cancel {
            return (true, DestinationPickerAction::Cancel);
        }

        let len = self.items.len();
        match action {
            SettingsAction::MoveUp => {
                if len == 0 || self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                self.selected -= 1;
                (true, DestinationPickerAction::None)
            }
            SettingsAction::MoveDown => {
                if len == 0 || self.selected + 1 >= len {
                    return (false, DestinationPickerAction::None);
                }
                self.selected += 1;
                (true, DestinationPickerAction::None)
            }
            SettingsAction::PageUp => {
                if len == 0 || self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = self.selected.saturating_sub(step);
                (true, DestinationPickerAction::None)
            }
            SettingsAction::PageDown => {
                if len == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next = self.selected.saturating_add(step).min(len - 1);
                let changed = next != self.selected;
                self.selected = next;
                (changed, DestinationPickerAction::None)
            }
            SettingsAction::First => {
                if self.selected == 0 {
                    return (false, DestinationPickerAction::None);
                }
                self.selected = 0;
                (true, DestinationPickerAction::None)
            }
            SettingsAction::Last => {
                if len == 0 {
                    return (false, DestinationPickerAction::None);
                }
                let last = len - 1;
                if self.selected == last {
                    return (false, DestinationPickerAction::None);
                }
                self.selected = last;
                (true, DestinationPickerAction::None)
            }
            SettingsAction::Confirm => (
                true,
                DestinationPickerAction::Select(self.selected_export()),
            ),
            _ => (false, DestinationPickerAction::None),
        }
    }
}
