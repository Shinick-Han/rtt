//! Notion review database picker state machine and renderer (`review-plan` R-19, RV-10).

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::ReviewDatabase;

use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::hit::{HitMap, HitTarget};
use crate::screens::settings::render::{
    render_span_line_clipped_with_hits, HitSpanLine, StyledSpanLine,
};
use crate::screens::settings::REVIEW_DB_INVALID_REASON;
use crate::theme::Theme;
use crate::wrap::{render_span_line_clipped, truncate_to_width, wrap_text};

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
    selected: Option<usize>,
    scroll_top: usize,
    viewport_height: usize,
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
        Self {
            items,
            problems,
            selected,
            scroll_top: 0,
            viewport_height: 0,
            enable_after_select,
        }
    }

    /// Returns all discovered Notion databases (both valid and dimmed invalid entries).
    #[must_use]
    pub fn items(&self) -> &[ReviewDatabase] {
        &self.items
    }

    /// Returns non-selectable discovery problem lines shown below the list in muted text.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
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

    /// Returns whether review should be enabled after selecting a database.
    #[must_use]
    pub fn enable_after_select(&self) -> bool {
        self.enable_after_select
    }

    /// Selects database row `index` only if it is within bounds and `valid == true`.
    pub fn select_row(&mut self, index: usize) -> bool {
        if !self.items.get(index).is_some_and(|db| db.valid) {
            return false;
        }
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
        if let Some(sel) = self.selected {
            if sel < self.scroll_top {
                self.scroll_top = sel;
            } else if sel >= self.scroll_top.saturating_add(viewport_height) {
                self.scroll_top = sel.saturating_add(1).saturating_sub(viewport_height);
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
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        if key.code == KeyCode::Esc {
            return (true, ReviewDbPickerAction::Cancel);
        }
        if !no_ctrl_alt {
            return (false, ReviewDbPickerAction::None);
        }

        let valid = self.valid_indices();
        if valid.is_empty() {
            return (false, ReviewDbPickerAction::None);
        }
        let cur_pos = self
            .selected
            .and_then(|sel| valid.iter().position(|&idx| idx == sel))
            .unwrap_or(0);

        match key.code {
            KeyCode::Up => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos - 1]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::Down => {
                if cur_pos + 1 >= valid.len() {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[cur_pos + 1]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::PageUp => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = Some(valid[cur_pos.saturating_sub(step)]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::PageDown => {
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next_pos = cur_pos.saturating_add(step).min(valid.len() - 1);
                let changed = next_pos != cur_pos;
                self.selected = Some(valid[next_pos]);
                (changed, ReviewDbPickerAction::None)
            }
            KeyCode::Home => {
                if cur_pos == 0 {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[0]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::End => {
                let last = valid.len() - 1;
                if cur_pos == last {
                    return (false, ReviewDbPickerAction::None);
                }
                self.selected = Some(valid[last]);
                (true, ReviewDbPickerAction::None)
            }
            KeyCode::Enter => {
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

/// Renders the Notion `Review database` picker (`review-plan` R-19, RV-10) inside `area`.
pub fn render_review_db_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ReviewDbPickerState,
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
    let clipped_title = truncate_to_width("Review database", width);
    buf.set_stringn(area.x, header_y, &clipped_title, width, primary_bold);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    let hint_y = area.y.saturating_add(area.height.saturating_sub(1));
    let hint_rows = u16::from(rem_after_header >= 2);
    let avail_h = rem_after_header.saturating_sub(hint_rows);

    // Pre-wrap RV-10 note (when any DB is invalid) and any discovery problems in muted text.
    let mut wrapped_notes: Vec<String> = Vec::new();
    let note_w = width.saturating_sub(2).max(1);
    if picker.has_invalid_items() {
        for line in wrap_text(REVIEW_DB_INVALID_REASON, note_w) {
            wrapped_notes.push(format!("  {line}"));
        }
    }
    for problem in picker.problems() {
        for line in wrap_text(problem, note_w) {
            wrapped_notes.push(format!("  {line}"));
        }
    }

    let item_count = picker.items().len();
    // Reserve room for RV-10 / discovery notes even when the database list scrolls.
    let min_list_h = (item_count.clamp(1, 3) as u16).min(avail_h);
    let max_note_block = avail_h.saturating_sub(min_list_h);
    let (note_spacer, note_rows) = if wrapped_notes.is_empty() || max_note_block == 0 {
        (0u16, 0u16)
    } else if max_note_block >= 2 {
        let rows = (wrapped_notes.len() as u16).min(max_note_block.saturating_sub(1));
        (1u16, rows)
    } else {
        (0u16, 1u16)
    };

    let list_h_u16 = avail_h
        .saturating_sub(note_spacer)
        .saturating_sub(note_rows);
    let list_y = header_y.saturating_add(1);
    let list_h = usize::from(list_h_u16);
    let scroll_top = picker.sync_scroll(list_h);
    let selected = picker.selected();

    let rendered_list_rows = if item_count == 0 {
        if list_h > 0 {
            let empty_msg = truncate_to_width("  No Notion databases found", width);
            buf.set_stringn(area.x, list_y, &empty_msg, width, muted);
            1u16
        } else {
            0u16
        }
    } else {
        for (row_offset, db) in picker
            .items()
            .iter()
            .skip(scroll_top)
            .take(list_h)
            .enumerate()
        {
            let idx = scroll_top + row_offset;
            let y = list_y.saturating_add(row_offset as u16);
            let style = if !db.valid {
                muted
            } else if selected == Some(idx) {
                primary_bold
            } else {
                body
            };
            let label = if db.title.trim().is_empty() {
                db.id.clone()
            } else {
                db.title.clone()
            };
            let spans: StyledSpanLine = vec![("  ".to_string(), muted), (label, style)];
            render_span_line_clipped(area.x, y, width, &spans, buf);
            hit_map.push(
                Rect::new(area.x, y, area.width, 1),
                HitTarget::PickerRow(idx),
            );
        }

        if item_count > list_h {
            if let Some(sb) = sb_area {
                let max_scroll = item_count.saturating_sub(list_h);
                let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                    .viewport_content_length(list_h)
                    .position(scroll_top.min(max_scroll));
                let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .track_symbol(None)
                    .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                    .thumb_style(theme.rule());
                StatefulWidget::render(
                    scrollbar,
                    Rect::new(sb.x, list_y, 1, list_h_u16),
                    buf,
                    &mut sb_state,
                );
            }
        }
        (item_count.min(list_h)) as u16
    };

    if note_rows > 0 {
        let mut py = list_y
            .saturating_add(rendered_list_rows)
            .saturating_add(note_spacer);
        let max_py = if hint_rows > 0 {
            hint_y
        } else {
            area.y.saturating_add(area.height)
        };
        for line in wrapped_notes.iter().take(usize::from(note_rows)) {
            if py >= max_py {
                break;
            }
            let clipped = truncate_to_width(line, width);
            buf.set_stringn(area.x, py, &clipped, width, muted);
            py = py.saturating_add(1);
        }
    }

    if hint_rows > 0 {
        let hint_spans: HitSpanLine = vec![
            ("↑".to_string(), body, Some(HitTarget::Key(KeyCode::Up))),
            ("↓".to_string(), body, Some(HitTarget::Key(KeyCode::Down))),
            (" Select   ".to_string(), muted, None),
            (
                "Enter".to_string(),
                body,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            (
                " OK".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Enter)),
            ),
            ("   ".to_string(), muted, None),
            ("Esc".to_string(), body, Some(HitTarget::Key(KeyCode::Esc))),
            (
                " Close".to_string(),
                muted,
                Some(HitTarget::Key(KeyCode::Esc)),
            ),
        ];
        render_span_line_clipped_with_hits(area.x, hint_y, width, &hint_spans, hit_map, buf);
    }
}
