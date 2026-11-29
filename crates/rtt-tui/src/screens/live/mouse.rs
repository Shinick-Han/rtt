//! Live-tab mouse handlers (`liveui-plan` sections 4.1, 5.2, M-3).

use std::time::Instant;

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::chrome::scrollbar_scroll_top;
use crate::hit::{HitTarget, MouseInput, ScrollTarget, WHEEL_STEP};
use crate::layout::drag_splitter_pct;
use crate::screens::live::timeline_bar::{rect_contains, TimelineDragState, TimelinePopover};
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
                let cleared = self.clear_note_item_selection();
                let focused = self.set_live_focus(focus);
                (cleared || focused, TuiAction::None)
            }

            MouseInput::Click {
                target: HitTarget::NoteItem(idx),
                ..
            }
            | MouseInput::DoubleClick {
                target: HitTarget::NoteItem(idx),
                ..
            } => (self.select_note_item(idx), TuiAction::None),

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
            HitTarget::LivePane
            | HitTarget::Scrollbar(ScrollTarget::Translation)
            | HitTarget::Timeline
            | HitTarget::TimelineMarker => {
                if down {
                    (self.scroll_down(WHEEL_STEP), TuiAction::None)
                } else {
                    self.scroll_up_live(WHEEL_STEP)
                }
            }
            HitTarget::NotesPane
            | HitTarget::NoteItem(_)
            | HitTarget::Scrollbar(ScrollTarget::Keynotes) => {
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
                self.clear_note_item_selection();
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
            self.clear_note_item_selection();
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

    /// Intercepts left-button press, drag, and release on the bottom Live timeline bar
    /// (`timeline-plan` T-5, T-6) without touching existing pane selection or focus.
    ///
    /// Returns `None` for wheel events when not dragging (letting normal wheel routing run T-7),
    /// modified mouse events (preserving Shift+drag terminal selection), and events outside the
    /// timeline bar when no timeline drag is active.
    pub(crate) fn try_handle_timeline_mouse(
        &mut self,
        ev: MouseEvent,
    ) -> Option<(bool, TuiAction)> {
        if ev
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }

        // H-5: Clicking an item inside the floating timeline popover jumps directly to its timestamp.
        if matches!(ev.kind, MouseEventKind::Down(MouseButton::Left))
            && self.live.timeline_popover.is_some()
            && self.active_tab == ActiveTab::Live
            && !self.is_settings_open()
            && !self.range_summary_ui.open
        {
            if let Some(target_ts) = self
                .live
                .timeline_popover_items
                .iter()
                .find(|(rect, _)| rect_contains(*rect, ev.column, ev.row))
                .map(|(_, ts)| *ts)
            {
                self.mouse_tracker.reset();
                self.live.timeline_popover = None;
                let (_, action) = self.jump_translation_to_timestamp(target_ts);
                return Some((true, action));
            }
            if self
                .live
                .timeline_popover_rect
                .is_some_and(|r| rect_contains(r, ev.column, ev.row))
            {
                self.mouse_tracker.reset();
                return Some((false, TuiAction::None));
            }
        }

        if let Some(mut drag) = self.live.timeline_drag {
            if self.active_tab != ActiveTab::Live
                || self.is_settings_open()
                || self.range_summary_ui.open
            {
                self.live.timeline_drag = None;
                return None;
            }
            match ev.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    let prev_x = drag.current_x;
                    drag.current_x = ev.column;
                    if ev.column != drag.anchor_x {
                        drag.moved = true;
                        self.live.timeline_popover = None;
                    }
                    self.live.timeline_drag = Some(drag);
                    return Some((drag.moved && prev_x != drag.current_x, TuiAction::None));
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.live.timeline_drag = None;
                    if drag.moved && drag.current_x != drag.anchor_x {
                        let Some(layout) = self.live.timeline_bar_layout else {
                            return Some((false, TuiAction::None));
                        };
                        let Some(scale) = self.live.timeline_cache.scale() else {
                            return Some((false, TuiAction::None));
                        };
                        let col_a = layout.screen_x_to_col(drag.anchor_x);
                        let col_b = layout.screen_x_to_col(drag.current_x);
                        let range = scale.cell_range_to_time_range(col_a, col_b);
                        self.live.timeline_range = Some(range);
                        self.live.timeline_popover = None;
                        return Some((true, TuiAction::None));
                    }
                    if drag.on_marker {
                        return Some(self.timeline_marker_click(drag.anchor_x));
                    }
                    let closed = self.live.timeline_popover.take().is_some();
                    let (jumped, act) = self.timeline_click_jump(drag.anchor_x);
                    return Some((closed || jumped, act));
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    return Some((false, TuiAction::None));
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    self.live.timeline_drag = None;
                }
                _ => return Some((false, TuiAction::None)),
            }
        }

        if matches!(ev.kind, MouseEventKind::Down(MouseButton::Left)) {
            let hit = self.hit_map.hit(ev.column, ev.row);
            let on_marker = hit == Some(HitTarget::TimelineMarker);
            if matches!(hit, Some(HitTarget::Timeline | HitTarget::TimelineMarker))
                && self.modal_allows_target(HitTarget::Timeline)
            {
                self.mouse_tracker.reset();
                if self.live.row_meta.is_empty() || self.live.timeline_bar_layout.is_none() {
                    return Some((false, TuiAction::None));
                }
                self.live.timeline_drag = Some(TimelineDragState {
                    anchor_x: ev.column,
                    current_x: ev.column,
                    moved: false,
                    on_marker,
                });
                return Some((false, TuiAction::None));
            }
        }

        None
    }

    fn timeline_marker_click(&mut self, x: u16) -> (bool, TuiAction) {
        let Some(layout) = self.live.timeline_bar_layout else {
            return (false, TuiAction::None);
        };
        let col = layout.screen_x_to_col(x);
        if matches!(self.live.timeline_popover, Some(p) if p.pinned && p.col == col) {
            self.live.timeline_popover = None;
            return (true, TuiAction::None);
        }
        let (_, action) = self.timeline_click_jump(x);
        if self.live.timeline_cache.has_items_near_col(col) {
            self.live.timeline_popover = Some(TimelinePopover { col, pinned: true });
        }
        (true, action)
    }

    fn timeline_click_jump(&mut self, x: u16) -> (bool, TuiAction) {
        let cleared_range = self.live.timeline_range.take().is_some();
        let Some(layout) = self.live.timeline_bar_layout else {
            return (cleared_range, TuiAction::None);
        };
        if layout.track_w == 0 || self.live.row_meta.is_empty() {
            return (cleared_range, TuiAction::None);
        }

        let total = self.live.last_total_lines;
        let vp_h = self.live.last_viewport_height;
        let max_scroll = total.saturating_sub(vp_h);
        let cur_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };

        let col = layout.screen_x_to_col(x);
        let is_now = x >= layout.now_x || col >= usize::from(layout.track_w.saturating_sub(1));
        if is_now {
            let delta = max_scroll.saturating_sub(cur_top);
            let scrolled = self.scroll_down(delta);
            return (cleared_range || scrolled, TuiAction::None);
        }

        let Some(target_ts) = self
            .live
            .timeline_cache
            .scale()
            .map(|scale| scale.cell_to_time(col))
        else {
            return (cleared_range, TuiAction::None);
        };
        let (jumped, act) = self.jump_translation_to_timestamp(target_ts);
        (cleared_range || jumped, act)
    }

    fn jump_translation_to_timestamp(
        &mut self,
        target_ts: rtt_core::Timestamp,
    ) -> (bool, TuiAction) {
        let total = self.live.last_total_lines;
        let vp_h = self.live.last_viewport_height;
        let max_scroll = total.saturating_sub(vp_h);
        let cur_top = if self.live.follow {
            max_scroll
        } else {
            self.live.scroll_top.min(max_scroll)
        };
        let Some(row_idx) = closest_row_for_timestamp(&self.live.row_meta, target_ts) else {
            return (false, TuiAction::None);
        };
        let target_line = self.live.row_line_starts.get(row_idx).copied().unwrap_or(0);
        let target_top = target_line.min(max_scroll);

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
        } else {
            (false, TuiAction::None)
        }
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
            HitTarget::NoteItem(_) => Some(SelectablePane::Notes),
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

fn closest_row_for_timestamp(
    row_meta: &[crate::screens::live::RowMeta],
    target: rtt_core::Timestamp,
) -> Option<usize> {
    if row_meta.is_empty() {
        return None;
    }
    let target_ms = target.as_millis();
    let idx = row_meta.partition_point(|m| m.at.as_millis() < target_ms);
    if idx == 0 {
        return Some(0);
    }
    if idx >= row_meta.len() {
        return Some(row_meta.len() - 1);
    }
    let prev_diff = target_ms.abs_diff(row_meta[idx - 1].at.as_millis());
    let next_diff = row_meta[idx].at.as_millis().abs_diff(target_ms);
    if prev_diff <= next_diff {
        Some(idx - 1)
    } else {
        Some(idx)
    }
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
