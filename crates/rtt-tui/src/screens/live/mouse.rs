//! Live-tab mouse handlers (`liveui-plan` sections 4.1, 5.2, M-3).

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::chrome::scrollbar_scroll_top;
use crate::hit::{HitTarget, MouseInput, ScrollTarget, WHEEL_STEP};
use crate::layout::drag_splitter_pct;
use crate::screens::live::ActiveSplitterDrag;
use crate::selection::{SelectablePane, Selection};
use crate::state::{ActiveTab, LangPanelRow, LiveFocus, TuiAction, TuiState};

impl TuiState {
    pub(crate) fn mouse_live(&mut self, input: MouseInput, now: Instant) -> (bool, TuiAction) {
        if is_splitter_mouse_input(input) {
            return self.mouse_live_splitter(input);
        }
        if is_scrollbar_mouse_input(input) {
            return self.mouse_live_scrollbar(input);
        }
        if is_selection_mouse_input(input) {
            return self.mouse_live_selection(input);
        }

        match input {
            MouseInput::Click {
                target: HitTarget::LivePane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::LivePane,
                ..
            } => (self.set_live_focus(LiveFocus::Translation), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::NotesPane,
                x,
                y,
            }
            | MouseInput::DoubleClick {
                target: HitTarget::NotesPane,
                x,
                y,
            } => {
                let focus = if self.point_in_summary_pane(x, y) {
                    LiveFocus::Summary
                } else {
                    LiveFocus::Notes
                };
                (self.set_live_focus(focus), TuiAction::None)
            }

            MouseInput::Click {
                target: HitTarget::SummaryPane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SummaryPane,
                ..
            } => (self.set_live_focus(LiveFocus::Summary), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::SayPane,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SayPane,
                ..
            } => (self.set_live_focus(LiveFocus::Say), TuiAction::None),

            MouseInput::Click {
                target: HitTarget::SayEntry(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::SayEntry(idx),
                ..
            } => {
                if let Some(text) = self.live.say.copy_entry(idx, now) {
                    (true, TuiAction::CopyToClipboard(text))
                } else {
                    (self.set_live_focus(LiveFocus::Say), TuiAction::None)
                }
            }

            MouseInput::Wheel { target, down } => self.mouse_live_wheel(target, down, now),

            MouseInput::Click {
                target: HitTarget::ReplyOption(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::ReplyOption(idx),
                ..
            } => {
                let Some(ch) = ['1', '2', '3'].get(idx).copied() else {
                    return (false, TuiAction::None);
                };
                self.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), now)
            }

            MouseInput::Click {
                target: HitTarget::LangPanelRow(row),
                x,
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::LangPanelRow(row),
                x,
                ..
            } => {
                let nav_code = match row {
                    LangPanelRow::Caption => KeyCode::Up,
                    LangPanelRow::Target => KeyCode::Down,
                };
                let (moved, _) = self.handle_key(KeyEvent::new(nav_code, KeyModifiers::NONE), now);
                if x >= self.lang_panel_value_x() {
                    // Clicking the value region cycles the value with Right (4.1).
                    let (cycled, action) =
                        self.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), now);
                    (moved || cycled, action)
                } else {
                    (moved, TuiAction::None)
                }
            }

            _ => (false, TuiAction::None),
        }
    }

    fn mouse_live_wheel(
        &mut self,
        target: HitTarget,
        down: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        match target {
            HitTarget::SayPane
            | HitTarget::SayEntry(_)
            | HitTarget::Scrollbar(ScrollTarget::SayList) => {
                let changed = if down {
                    self.say_scroll_down(WHEEL_STEP)
                } else {
                    self.say_scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }
            HitTarget::LivePane | HitTarget::Scrollbar(ScrollTarget::Translation) => {
                if down {
                    (self.scroll_down(WHEEL_STEP), TuiAction::None)
                } else {
                    self.scroll_up_live(WHEEL_STEP)
                }
            }
            HitTarget::NotesPane | HitTarget::Scrollbar(ScrollTarget::Keynotes) => {
                let changed = if down {
                    self.notes_scroll_down(WHEEL_STEP)
                } else {
                    self.notes_scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }
            HitTarget::SummaryPane | HitTarget::Scrollbar(ScrollTarget::Summary) => {
                let changed = if down {
                    self.summary_scroll_down(WHEEL_STEP)
                } else {
                    self.summary_scroll_up(WHEEL_STEP)
                };
                (changed, TuiAction::None)
            }
            HitTarget::LangPanelRow(_) => {
                let code = if down { KeyCode::Down } else { KeyCode::Up };
                self.handle_key(KeyEvent::new(code, KeyModifiers::NONE), now)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_live_scrollbar(&mut self, input: MouseInput) -> (bool, TuiAction) {
        match input {
            MouseInput::ScrollbarDragStart { target, y } => {
                if self.active_tab != ActiveTab::Live {
                    return (false, TuiAction::None);
                }
                if matches!(
                    target,
                    ScrollTarget::Translation
                        | ScrollTarget::Keynotes
                        | ScrollTarget::Summary
                        | ScrollTarget::SayList
                ) {
                    self.live.active_scrollbar_drag = Some(target);
                    self.apply_live_scrollbar_drag(target, y)
                } else {
                    (false, TuiAction::None)
                }
            }
            MouseInput::ScrollbarDragMove { y } => {
                if self.active_tab != ActiveTab::Live {
                    self.live.active_scrollbar_drag = None;
                    return (false, TuiAction::None);
                }
                let Some(target) = self.live.active_scrollbar_drag else {
                    return (false, TuiAction::None);
                };
                self.apply_live_scrollbar_drag(target, y)
            }
            MouseInput::ScrollbarDragEnd => {
                self.live.active_scrollbar_drag = None;
                (false, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn apply_live_scrollbar_drag(&mut self, target: ScrollTarget, y: u16) -> (bool, TuiAction) {
        match target {
            ScrollTarget::Translation => {
                let Some(sb) = self.live.sb_translation else {
                    return (false, TuiAction::None);
                };
                let total = self.live.last_total_lines;
                let vp_h = self.live.last_viewport_height;
                let target_top = scrollbar_scroll_top(sb, total, vp_h, y);
                let max_scroll = total.saturating_sub(vp_h);
                let cur_top = if self.live.follow {
                    max_scroll
                } else {
                    self.live.scroll_top.min(max_scroll)
                };
                if target_top < cur_top {
                    let (scrolled, _) = self.scroll_up_live(cur_top - target_top);
                    if target_top == 0 {
                        let (req_changed, req_action) = self.scroll_up_live(1);
                        return (scrolled || req_changed, req_action);
                    }
                    (scrolled, TuiAction::None)
                } else if target_top > cur_top {
                    (self.scroll_down(target_top - cur_top), TuiAction::None)
                } else if target_top == 0 && max_scroll > 0 {
                    self.scroll_up_live(1)
                } else if target_top == max_scroll && !self.live.follow {
                    (self.scroll_down(0), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            ScrollTarget::Keynotes => {
                let Some(sb) = self.live.sb_keynotes else {
                    return (false, TuiAction::None);
                };
                let total = self.live.notes_total_lines;
                let vp_h = self.live.notes_viewport_height;
                let target_top = scrollbar_scroll_top(sb, total, vp_h, y);
                let max_scroll = total.saturating_sub(vp_h);
                let cur_top = if self.live.notes_follow {
                    max_scroll
                } else {
                    self.live.notes_scroll_top.min(max_scroll)
                };
                if target_top < cur_top {
                    (self.notes_scroll_up(cur_top - target_top), TuiAction::None)
                } else if target_top > cur_top {
                    (
                        self.notes_scroll_down(target_top - cur_top),
                        TuiAction::None,
                    )
                } else {
                    (false, TuiAction::None)
                }
            }
            ScrollTarget::Summary => {
                let Some(sb) = self.live.sb_summary else {
                    return (false, TuiAction::None);
                };
                let total = self.live.summary_total_lines;
                let vp_h = self.live.summary_viewport_height;
                let target_top = scrollbar_scroll_top(sb, total, vp_h, y);
                let max_scroll = total.saturating_sub(vp_h);
                let cur_top = self.live.summary_scroll_top.min(max_scroll);
                if target_top < cur_top {
                    (
                        self.summary_scroll_up(cur_top - target_top),
                        TuiAction::None,
                    )
                } else if target_top > cur_top {
                    (
                        self.summary_scroll_down(target_top - cur_top),
                        TuiAction::None,
                    )
                } else {
                    (false, TuiAction::None)
                }
            }
            ScrollTarget::SayList => {
                let Some(sb) = self.live.sb_say else {
                    return (false, TuiAction::None);
                };
                let total = self.live.say.total_lines;
                let vp_h = self.live.say.viewport_height;
                let target_top = scrollbar_scroll_top(sb, total, vp_h, y);
                let max_scroll = total.saturating_sub(vp_h);
                let cur_top = if self.live.say.follow {
                    max_scroll
                } else {
                    self.live.say.scroll_top.min(max_scroll)
                };
                if target_top < cur_top {
                    (self.say_scroll_up(cur_top - target_top), TuiAction::None)
                } else if target_top > cur_top {
                    (self.say_scroll_down(target_top - cur_top), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_live_splitter(&mut self, input: MouseInput) -> (bool, TuiAction) {
        match input {
            MouseInput::DragStart { splitter, .. } => {
                if self.active_tab == ActiveTab::Live {
                    self.live.active_drag = Some(ActiveSplitterDrag {
                        splitter,
                        moved: false,
                    });
                }
                (false, TuiAction::None)
            }
            MouseInput::DragMove { x, y } => {
                if self.active_tab != ActiveTab::Live {
                    self.live.active_drag = None;
                    return (false, TuiAction::None);
                }
                let Some(drag) = self.live.active_drag else {
                    return (false, TuiAction::None);
                };
                let Some(interior) = self.live.last_live_interior else {
                    return (false, TuiAction::None);
                };
                let flags = self.live_layout_flags();
                let Some(pct) =
                    drag_splitter_pct(drag.splitter, interior, &self.live.pane_sizes, flags, x, y)
                else {
                    return (false, TuiAction::None);
                };
                let changed = self.live.pane_sizes.pct(drag.splitter) != pct
                    || !self.live.pane_sizes.is_custom(drag.splitter);
                if changed {
                    self.live.pane_sizes.set_pct(drag.splitter, pct);
                    if let Some(active) = self.live.active_drag.as_mut() {
                        active.moved = true;
                    }
                }
                (changed, TuiAction::None)
            }
            MouseInput::DragEnd => {
                if let Some(drag) = self.live.active_drag.take() {
                    if drag.moved {
                        self.live.pending_layout_save = Some(self.live.pane_sizes);
                    }
                }
                (false, TuiAction::None)
            }
            MouseInput::DoubleClick {
                target: HitTarget::Splitter(splitter),
                ..
            } => {
                self.live.active_drag = None;
                if self.active_tab != ActiveTab::Live {
                    return (false, TuiAction::None);
                }
                self.live.pane_sizes.reset_splitter(splitter);
                self.live.pending_layout_save = Some(self.live.pane_sizes);
                (true, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_live_selection(&mut self, input: MouseInput) -> (bool, TuiAction) {
        match input {
            MouseInput::SelectStart {
                target,
                anchor_x,
                anchor_y,
                x,
                y,
            } => {
                if self.active_tab != ActiveTab::Live {
                    return (false, TuiAction::None);
                }
                let Some(pane) = self.selectable_pane_for_target(target, anchor_x, anchor_y) else {
                    return (false, TuiAction::None);
                };
                let vp = self.live.selection.pane_cache(pane).viewport;
                if !vp.contains(anchor_x, anchor_y) {
                    return (false, TuiAction::None);
                }
                let total_lines = self.pane_selectable_lines(pane).len();
                let Some(anchor) = vp.map_point(total_lines, anchor_x, anchor_y) else {
                    return (false, TuiAction::None);
                };
                if pane == SelectablePane::Say {
                    self.live.say.copied_id = None;
                    self.live.say.copied_until = None;
                }
                let (_, head) = self.scroll_and_map_selection_point(pane, x, y);
                let head = head.unwrap_or(anchor);
                self.live.selection.selection = Some(Selection { pane, anchor, head });
                self.live.selection.dragging = true;
                (true, TuiAction::None)
            }
            MouseInput::SelectMove { x, y } => {
                if self.active_tab != ActiveTab::Live || !self.live.selection.dragging {
                    return (false, TuiAction::None);
                }
                let Some(mut sel) = self.live.selection.selection else {
                    self.live.selection.dragging = false;
                    return (false, TuiAction::None);
                };
                let (scrolled, next_head) = self.scroll_and_map_selection_point(sel.pane, x, y);
                let Some(head) = next_head else {
                    return (scrolled, TuiAction::None);
                };
                let changed = scrolled || sel.head != head;
                sel.head = head;
                self.live.selection.selection = Some(sel);
                (changed, TuiAction::None)
            }
            MouseInput::SelectWheel {
                target,
                start,
                down,
                x,
                y,
            } => self.mouse_live_select_wheel(target, start, down, x, y),
            MouseInput::SelectEnd => {
                self.live.selection.dragging = false;
                (false, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }

    fn mouse_live_select_wheel(
        &mut self,
        target: HitTarget,
        start: Option<(u16, u16)>,
        down: bool,
        x: u16,
        y: u16,
    ) -> (bool, TuiAction) {
        if self.active_tab != ActiveTab::Live {
            return (false, TuiAction::None);
        }
        if let Some((anchor_x, anchor_y)) = start {
            let Some(pane) = self.selectable_pane_for_target(target, anchor_x, anchor_y) else {
                return (false, TuiAction::None);
            };
            let vp = self.live.selection.pane_cache(pane).viewport;
            if !vp.contains(anchor_x, anchor_y) {
                return (false, TuiAction::None);
            }
            let total_lines = self.pane_selectable_lines(pane).len();
            let Some(anchor) = vp.map_point(total_lines, anchor_x, anchor_y) else {
                return (false, TuiAction::None);
            };
            if pane == SelectablePane::Say {
                self.live.say.copied_id = None;
                self.live.say.copied_until = None;
            }
            let (_, head) = self.wheel_scroll_and_map_selection_point(pane, down, x, y);
            let head = head.unwrap_or(anchor);
            self.live.selection.selection = Some(Selection { pane, anchor, head });
            self.live.selection.dragging = true;
            return (true, TuiAction::None);
        }

        if !self.live.selection.dragging {
            return (false, TuiAction::None);
        }
        let Some(mut sel) = self.live.selection.selection else {
            self.live.selection.dragging = false;
            return (false, TuiAction::None);
        };
        let (scrolled, next_head) = self.wheel_scroll_and_map_selection_point(sel.pane, down, x, y);
        let Some(head) = next_head else {
            return (scrolled, TuiAction::None);
        };
        let changed = scrolled || sel.head != head;
        sel.head = head;
        self.live.selection.selection = Some(sel);
        (changed, TuiAction::None)
    }

    fn scroll_pane_lines(&mut self, pane: SelectablePane, down: bool, step: usize) -> bool {
        if down {
            match pane {
                SelectablePane::Translation => self.scroll_down(step),
                SelectablePane::Notes => self.notes_scroll_down(step),
                SelectablePane::Summary => self.summary_scroll_down(step),
                SelectablePane::Say => self.say_scroll_down(step),
            }
        } else {
            match pane {
                SelectablePane::Translation => self.scroll_up(step),
                SelectablePane::Notes => self.notes_scroll_up(step),
                SelectablePane::Summary => self.summary_scroll_up(step),
                SelectablePane::Say => self.say_scroll_up(step),
            }
        }
    }

    fn pane_scroll_top(&self, pane: SelectablePane) -> usize {
        match pane {
            SelectablePane::Translation => self.scroll_top(),
            SelectablePane::Notes => self.notes_scroll_top(),
            SelectablePane::Summary => self.summary_scroll_top(),
            SelectablePane::Say => self.say_scroll_top(),
        }
    }

    fn wheel_scroll_and_map_selection_point(
        &mut self,
        pane: SelectablePane,
        down: bool,
        x: u16,
        y: u16,
    ) -> (bool, Option<(usize, usize)>) {
        let mut vp = self.live.selection.pane_cache(pane).viewport;
        let total_lines = self.pane_selectable_lines(pane).len();
        if vp.area.width == 0 || vp.area.height == 0 || total_lines == 0 {
            return (false, None);
        }
        let scrolled = self.scroll_pane_lines(pane, down, WHEEL_STEP);
        if scrolled {
            let new_top = self.pane_scroll_top(pane);
            vp.scroll_top = new_top;
            self.live.selection.pane_cache_mut(pane).viewport.scroll_top = new_top;
        }
        (scrolled, vp.map_point(total_lines, x, y))
    }

    fn scroll_and_map_selection_point(
        &mut self,
        pane: SelectablePane,
        x: u16,
        y: u16,
    ) -> (bool, Option<(usize, usize)>) {
        let mut vp = self.live.selection.pane_cache(pane).viewport;
        let total_lines = self.pane_selectable_lines(pane).len();
        if vp.area.width == 0 || vp.area.height == 0 || total_lines == 0 {
            return (false, None);
        }

        let mut scrolled = false;
        let area_bottom = vp.area.y.saturating_add(vp.area.height);
        if y < vp.area.y {
            scrolled = self.scroll_pane_lines(pane, false, 1);
        } else if y >= area_bottom {
            scrolled = self.scroll_pane_lines(pane, true, 1);
        }

        if scrolled {
            let new_top = self.pane_scroll_top(pane);
            vp.scroll_top = new_top;
            self.live.selection.pane_cache_mut(pane).viewport.scroll_top = new_top;
        }

        (scrolled, vp.map_point(total_lines, x, y))
    }

    fn point_in_summary_pane(&self, x: u16, y: u16) -> bool {
        self.live.last_summary_rect.is_some_and(|r| {
            r.width > 0
                && r.height > 0
                && x >= r.x
                && x < r.x.saturating_add(r.width)
                && y >= r.y
                && y < r.y.saturating_add(r.height)
        })
    }

    fn selectable_pane_for_target(
        &self,
        target: HitTarget,
        anchor_x: u16,
        anchor_y: u16,
    ) -> Option<SelectablePane> {
        match target {
            HitTarget::LivePane => Some(SelectablePane::Translation),
            HitTarget::NotesPane => {
                if self.point_in_summary_pane(anchor_x, anchor_y) {
                    Some(SelectablePane::Summary)
                } else {
                    Some(SelectablePane::Notes)
                }
            }
            HitTarget::SummaryPane => Some(SelectablePane::Summary),
            HitTarget::SayPane | HitTarget::SayEntry(_) => Some(SelectablePane::Say),
            _ => None,
        }
    }
}

const fn is_scrollbar_mouse_input(input: MouseInput) -> bool {
    matches!(
        input,
        MouseInput::ScrollbarDragStart { .. }
            | MouseInput::ScrollbarDragMove { .. }
            | MouseInput::ScrollbarDragEnd
    )
}

const fn is_selection_mouse_input(input: MouseInput) -> bool {
    matches!(
        input,
        MouseInput::SelectStart { .. }
            | MouseInput::SelectMove { .. }
            | MouseInput::SelectWheel { .. }
            | MouseInput::SelectEnd
    )
}

const fn is_splitter_mouse_input(input: MouseInput) -> bool {
    matches!(
        input,
        MouseInput::DragStart { .. }
            | MouseInput::DragMove { .. }
            | MouseInput::DragEnd
            | MouseInput::Click {
                target: HitTarget::Splitter(_),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::Splitter(_),
                ..
            }
            | MouseInput::Wheel {
                target: HitTarget::Splitter(_),
                ..
            }
    )
}
