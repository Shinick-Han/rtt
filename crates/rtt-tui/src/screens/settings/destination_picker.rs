//! Notes export destination picker state machine and renderer (`notes-plan` N-U5).

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::{Destination, NotesExport};

use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::hit::{HitMap, HitTarget, ScrollTarget};
use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::render::{render_settings_subview_hints, StyledSpanLine};
use crate::theme::Theme;
use crate::wrap::{render_span_line_clipped, truncate_to_width, wrap_text};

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

    /// Returns non-selectable discovery problem lines shown below the list in muted text.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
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

/// Renders the Notes `Export to` destination picker (`notes-plan` N-U5) inside `area`.
pub fn render_destination_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut DestinationPickerState,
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

    // Row 0: title
    let header_y = area.y;
    let clipped_title = truncate_to_width("Export to", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    // Reserve bottom row for key hints.
    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let avail_h = rem_after_header.saturating_sub(hint_rows);

    // Pre-wrap non-selectable problem lines shown in muted style below the selectable items.
    let mut wrapped_problems: Vec<String> = Vec::new();
    let problem_w = width.saturating_sub(2).max(1);
    for problem in picker.problems() {
        for line in wrap_text(problem, problem_w) {
            wrapped_problems.push(format!("  {line}"));
        }
    }

    // Ensure at least 1 row for selectable items; allocate remaining space to problems below.
    let min_list_h = (picker.items().len().min(avail_h as usize)).max(1) as u16;
    let max_problem_block = avail_h.saturating_sub(min_list_h.min(avail_h));
    let (problem_spacer, problem_rows) = if wrapped_problems.is_empty() || max_problem_block == 0 {
        (0u16, 0u16)
    } else if max_problem_block >= 2 {
        let rows = (wrapped_problems.len() as u16).min(max_problem_block.saturating_sub(1));
        (1u16, rows)
    } else {
        (0u16, 1u16)
    };

    let list_h_u16 = avail_h
        .saturating_sub(problem_spacer)
        .saturating_sub(problem_rows);
    let list_y = header_y.saturating_add(1);
    let list_h = usize::from(list_h_u16);
    let total = picker.items().len();
    let scroll_top = picker.sync_scroll(list_h);
    let selected = picker.selected();

    for (row_offset, dest) in picker
        .items()
        .iter()
        .skip(scroll_top)
        .take(list_h)
        .enumerate()
    {
        let idx = scroll_top + row_offset;
        let y = list_y.saturating_add(row_offset as u16);
        let style = if idx == selected { primary_bold } else { body };
        let spans: StyledSpanLine = vec![("  ".to_string(), muted), (dest.label.clone(), style)];
        render_span_line_clipped(area.x, y, width, &spans, buf);
        hit_map.push(
            Rect::new(area.x, y, area.width, 1),
            HitTarget::PickerRow(idx),
        );
    }

    if total > list_h {
        if let Some(sb) = sb_area {
            let sb_rect = Rect::new(sb.x, list_y, 1, list_h_u16);
            let max_scroll = total.saturating_sub(list_h);
            let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                .viewport_content_length(list_h)
                .position(scroll_top.min(max_scroll));
            let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(None)
                .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                .thumb_style(theme.rule());
            StatefulWidget::render(scrollbar, sb_rect, buf, &mut sb_state);
            hit_map.push(sb_rect, HitTarget::Scrollbar(ScrollTarget::SettingsList));
        }
    }

    if problem_rows > 0 {
        let rendered_list_rows = (total.min(list_h)) as u16;
        let mut py = list_y
            .saturating_add(rendered_list_rows)
            .saturating_add(problem_spacer);
        let max_py = if hint_rows > 0 {
            hint_y
        } else {
            area.y.saturating_add(area.height)
        };
        for line in wrapped_problems.iter().take(usize::from(problem_rows)) {
            if py >= max_py {
                break;
            }
            let clipped = truncate_to_width(line, width);
            buf.set_stringn(area.x, py, &clipped, width, muted);
            py = py.saturating_add(1);
        }
    }

    if hint_rows > 0 {
        render_settings_subview_hints(
            area.x,
            hint_y,
            width,
            KeyContext::SettingsDestinationPicker,
            theme,
            hit_map,
            buf,
        );
    }
}
