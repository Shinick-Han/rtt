//! Mouse hit-testing map and event classifier (`liveui-plan` sections 4 & 5.1).

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::layout::Splitter;
use crate::state::{ActiveTab, LangPanelRow};

/// Maximum elapsed time between two clicks on the same target to count as a double-click (M-2).
pub const DOUBLE_CLICK_MS: u64 = 400;

/// Number of line/item steps triggered by a single mouse wheel tick (M-3).
pub const WHEEL_STEP: usize = 3;

/// Scrollable pane or list whose vertical scrollbar column can be dragged (`sbdrag-plan` C0-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    /// Live translation history pane scrollbar.
    Translation,
    /// Live notes keynotes pane scrollbar.
    Keynotes,
    /// Live notes split summary pane scrollbar.
    Summary,
    /// Live Say translated list scrollbar.
    SayList,
    /// Sessions tab session list scrollbar.
    Sessions,
    /// Playback tab transcript scrollbar.
    Player,
    /// Settings popup overview body scrollbar.
    SettingsPopup,
    /// Settings dropdown or picker list scrollbar.
    SettingsList,
    /// Ad-hoc range summary popup body scrollbar (`timeline-plan` C0-3).
    RangeSummary,
}

/// What a screen cell does when clicked or scrolled (`liveui-plan` section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    /// Top-border tab label (M-6).
    Tab(ActiveTab),
    /// Same as pressing this key without modifiers (hint-bar buttons, status bar, `‹` / `›`).
    Key(KeyCode),
    /// Same as pressing this key with explicit modifiers (e.g. `Ctrl+L`).
    KeyWith(KeyCode, KeyModifiers),
    /// Live translation pane area.
    LivePane,
    /// Live notes pane area.
    NotesPane,
    /// Live notes split summary sub-pane area (`notesplit-plan` 3.4).
    SummaryPane,
    /// Reply suggestion option index (`0..3`).
    ReplyOption(usize),
    /// Row inside the F10 language selection panel.
    LangPanelRow(LangPanelRow),
    /// Row index inside the Sessions list.
    SessionRow(usize),
    /// Row index inside the audio file explorer.
    ExplorerRow(usize),
    /// Transcript line index inside the Playback screen.
    PlayerLine(usize),
    /// Playback progress bar cells: `x0` is the first cell, `width` is the bar width.
    PlayerProgress {
        /// Leftmost cell column of the progress bar.
        x0: u16,
        /// Width of the progress bar in terminal cells.
        width: u16,
    },
    /// Row index inside the Settings overview list.
    SettingsRow(usize),
    /// Row index inside a model, export destination, review, or settings dropdown picker.
    PickerRow(usize),
    /// A visible choice in the Live reply coach overlay.
    CoachPickerRow(usize),
    /// A tab in either reply coach picker.
    CoachPickerTab(rtt_core::CoachTab),
    /// Top-border `Settings` trigger text opening the Settings popup (`setpop-plan` 3.1).
    SettingsButton,
    /// Non-interactive interior/border area of the Settings popup (`setpop-plan` 3.1).
    SettingsPopup,
    /// Full-screen backdrop behind the Settings popup; clicking closes the popup (`setpop-plan` 3.1).
    SettingsBackdrop,
    /// Non-interactive border/header/note area of an open Settings dropdown (`setpop-plan` 3.3).
    SettingsDropdownFrame,
    /// Area outside an open Settings dropdown; clicking closes only the dropdown (`setpop-plan` 3.3).
    SettingsDropdownBackdrop,
    /// Draggable pane border splitter in the Live tab (`say-plan` 3.5).
    Splitter(Splitter),
    /// Live Say pane area (input line, empty list, or divider; focus on click, scroll on wheel).
    SayPane,
    /// Translated entry index inside the Live Say list (click copies translation, wheel scrolls).
    SayEntry(usize),
    /// Vertical scrollbar column for a scrollable pane or list (`sbdrag-plan` C0-1).
    Scrollbar(ScrollTarget),
    /// Bottom Live timeline bar (`timeline-plan` C0-3).
    Timeline,
    /// Clickable keynote/memo row index inside the Live notes pane (`annot-plan` C0-3).
    NoteItem(usize),
    /// Marker cell on the Live timeline bar (`annot-plan` C0-3).
    TimelineMarker,
}

/// Frame-scoped registry of clickable/scrollable screen rectangles (`liveui-plan` M-4).
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    entries: Vec<(Rect, HitTarget)>,
}

impl HitMap {
    /// Creates an empty hit map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes all registered hit regions (called before each frame draw).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Registers `target` for all cells inside `area`. Empty areas are ignored.
    pub fn push(&mut self, area: Rect, target: HitTarget) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        self.entries.push((area, target));
    }

    /// Resolves the topmost target containing `(x, y)`. Last pushed match wins (M-4).
    #[must_use]
    pub fn hit(&self, x: u16, y: u16) -> Option<HitTarget> {
        self.entries
            .iter()
            .rev()
            .find(|(rect, _)| {
                x >= rect.x
                    && x < rect.x.saturating_add(rect.width)
                    && y >= rect.y
                    && y < rect.y.saturating_add(rect.height)
            })
            .map(|(_, target)| *target)
    }

    /// Returns `true` when no hit regions are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns all registered `(Rect, HitTarget)` pairs in push order.
    #[must_use]
    pub fn entries(&self) -> &[(Rect, HitTarget)] {
        &self.entries
    }
}

/// Classified mouse gesture mapped onto a [`HitTarget`] (`liveui-plan` section 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseInput {
    /// Single left-button press on `target` at `(x, y)`.
    Click {
        /// Hit target under the pointer.
        target: HitTarget,
        /// Column coordinate of the click.
        x: u16,
        /// Row coordinate of the click.
        y: u16,
    },
    /// Second left-button press on the same `target` within [`DOUBLE_CLICK_MS`] and ±1 cell.
    DoubleClick {
        /// Hit target under the pointer.
        target: HitTarget,
        /// Column coordinate of the second click.
        x: u16,
        /// Row coordinate of the second click.
        y: u16,
    },
    /// Vertical scroll wheel event over `target` (`down == true` for scroll down).
    Wheel {
        /// Hit target under the pointer.
        target: HitTarget,
        /// `true` when scrolling down, `false` when scrolling up.
        down: bool,
    },
    /// Left-button press on a pane border [`Splitter`] beginning a drag (`say-plan` 3.5).
    DragStart {
        /// Splitter border being dragged.
        splitter: Splitter,
        /// Column coordinate where the drag started.
        x: u16,
        /// Row coordinate where the drag started.
        y: u16,
    },
    /// Pointer movement while dragging a splitter (continues even outside the splitter rect).
    DragMove {
        /// Current column coordinate.
        x: u16,
        /// Current row coordinate.
        y: u16,
    },
    /// Left-button release ending an active splitter drag.
    DragEnd,
    /// Left-button drag started inside a selectable pane after moving at least one cell
    /// (`keep-plan` 3.5).
    SelectStart {
        /// Selectable pane target under the initial press.
        target: HitTarget,
        /// Column coordinate where the left button was originally pressed.
        anchor_x: u16,
        /// Row coordinate where the left button was originally pressed.
        anchor_y: u16,
        /// Current column coordinate (at least one cell away from anchor).
        x: u16,
        /// Current row coordinate.
        y: u16,
    },
    /// Pointer movement while dragging a pane text selection (continues outside the pane rect).
    SelectMove {
        /// Current column coordinate.
        x: u16,
        /// Current row coordinate.
        y: u16,
    },
    /// Vertical scroll wheel while a pane text selection is active or pending (left button held
    /// inside a selectable pane, `wheelsel-plan` C-1).
    SelectWheel {
        /// Selectable pane target where the selection began.
        target: HitTarget,
        /// Initial press `(anchor_x, anchor_y)` when selection had not started yet (`WS-3`), or
        /// `None` once selection is already active (`WS-1`).
        start: Option<(u16, u16)>,
        /// `true` when scrolling down, `false` when scrolling up.
        down: bool,
        /// Current pointer column coordinate of the wheel event.
        x: u16,
        /// Current pointer row coordinate of the wheel event.
        y: u16,
    },
    /// Left-button release ending an active pane text selection drag.
    SelectEnd,
    /// Left-button press on a vertical scrollbar column beginning a drag (`sbdrag-plan` C0-2).
    ScrollbarDragStart {
        /// Scrollable pane or list whose scrollbar is being dragged.
        target: ScrollTarget,
        /// Row coordinate where the scrollbar was pressed.
        y: u16,
    },
    /// Pointer movement while dragging a vertical scrollbar (continues outside the column).
    ScrollbarDragMove {
        /// Current row coordinate.
        y: u16,
    },
    /// Left-button release ending an active scrollbar drag.
    ScrollbarDragEnd,
    /// Buttonless pointer movement at `(x, y)` (`annot-plan` C0-3).
    Hover {
        /// Column coordinate of the pointer.
        x: u16,
        /// Row coordinate of the pointer.
        y: u16,
    },
}

impl MouseInput {
    /// Returns the [`HitTarget`] associated with this mouse gesture, or `None` for
    /// drag/selection/scrollbar continuation and completion gestures (`DragMove`, `DragEnd`,
    /// `SelectMove`, `SelectEnd`, `ScrollbarDragMove`, `ScrollbarDragEnd`, `Hover`).
    #[must_use]
    pub const fn target(self) -> Option<HitTarget> {
        match self {
            Self::Click { target, .. }
            | Self::DoubleClick { target, .. }
            | Self::Wheel { target, .. }
            | Self::SelectStart { target, .. }
            | Self::SelectWheel { target, .. } => Some(target),
            Self::DragStart { splitter, .. } => Some(HitTarget::Splitter(splitter)),
            Self::ScrollbarDragStart { target, .. } => Some(HitTarget::Scrollbar(target)),
            Self::DragMove { .. }
            | Self::DragEnd
            | Self::SelectMove { .. }
            | Self::SelectEnd
            | Self::ScrollbarDragMove { .. }
            | Self::ScrollbarDragEnd
            | Self::Hover { .. } => None,
        }
    }
}

const fn is_selectable_target(target: HitTarget) -> bool {
    matches!(
        target,
        HitTarget::LivePane
            | HitTarget::NotesPane
            | HitTarget::NoteItem(_)
            | HitTarget::SummaryPane
            | HitTarget::SayPane
            | HitTarget::SayEntry(_)
    )
}

#[derive(Debug, Clone, Copy)]
struct LastClick {
    target: HitTarget,
    x: u16,
    y: u16,
    at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct PendingSelect {
    target: HitTarget,
    anchor_x: u16,
    anchor_y: u16,
    active: bool,
}

/// Turns raw crossterm [`MouseEvent`]s into [`MouseInput`] gestures (M-2, double-click timing,
/// splitter drag tracking, scrollbar drag tracking, pane drag-selection tracking).
#[derive(Debug, Default)]
pub struct MouseTracker {
    last_click: Option<LastClick>,
    active_drag: Option<Splitter>,
    active_scrollbar: Option<ScrollTarget>,
    pending_select: Option<PendingSelect>,
}

impl MouseTracker {
    /// Creates a fresh mouse tracker with no recorded prior click or active drag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears recorded double-click history and any in-progress splitter drag, scrollbar drag,
    /// or text selection.
    pub fn reset(&mut self) {
        self.last_click = None;
        self.active_drag = None;
        self.active_scrollbar = None;
        self.pending_select = None;
    }

    /// Returns the splitter currently being dragged, if any.
    #[must_use]
    pub const fn active_drag(&self) -> Option<Splitter> {
        self.active_drag
    }

    /// Returns the scrollbar target currently being dragged, if any.
    #[must_use]
    pub const fn active_scrollbar(&self) -> Option<ScrollTarget> {
        self.active_scrollbar
    }

    /// Returns `true` while a pane text-selection drag is actively in progress.
    #[must_use]
    pub const fn active_select(&self) -> bool {
        matches!(self.pending_select, Some(sel) if sel.active)
    }

    /// Classifies `ev` against `map` at timestamp `now` according to M-2, `say-plan` 3.5,
    /// `keep-plan` 3.5, `wheelsel-plan`, and `sbdrag-plan` C0-2 rules:
    /// - Ignores any event with `Shift`, `Ctrl`, or `Alt` modifiers held.
    /// - Ignores right/middle buttons, hover moves, horizontal scroll, and non-drag release/drag.
    /// - Pressing left button on [`HitTarget::Scrollbar`] emits [`MouseInput::ScrollbarDragStart`]
    ///   (never `Click`, `DoubleClick`, or selection), tracks drags as
    ///   [`MouseInput::ScrollbarDragMove`] even outside the scrollbar column, drops scroll wheel
    ///   events while dragging, and ends with [`MouseInput::ScrollbarDragEnd`] on release.
    /// - Pressing left button on [`HitTarget::Splitter`] emits [`MouseInput::DragStart`] and
    ///   tracks subsequent left-button drags (even outside the splitter rect) as
    ///   [`MouseInput::DragMove`] until left-button release emits [`MouseInput::DragEnd`].
    /// - Pressing left button inside a selectable Live pane (`LivePane`, `NotesPane`, `SummaryPane`,
    ///   `SayPane`, `SayEntry`) still emits [`MouseInput::Click`] (or [`MouseInput::DoubleClick`])
    ///   immediately, and starts a text selection ([`MouseInput::SelectStart`]) only if dragged by
    ///   at least one cell before release.
    /// - Promotes a second left-click on the same target (including splitters when not dragged)
    ///   within [`DOUBLE_CLICK_MS`] and ±1 cell (in both x and y) to [`MouseInput::DoubleClick`].
    pub fn classify(&mut self, ev: MouseEvent, map: &HitMap, now: Instant) -> Option<MouseInput> {
        if ev
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }

        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => self.classify_left_down(ev, map, now),
            MouseEventKind::Drag(MouseButton::Left) => self.classify_left_drag(ev),
            MouseEventKind::Up(MouseButton::Left) => {
                if self.active_drag.take().is_some() {
                    Some(MouseInput::DragEnd)
                } else if self.active_scrollbar.take().is_some() {
                    Some(MouseInput::ScrollbarDragEnd)
                } else if let Some(sel) = self.pending_select.take() {
                    if sel.active {
                        Some(MouseInput::SelectEnd)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => self.classify_wheel(ev, map),
            MouseEventKind::Moved => {
                if self.active_drag.is_some()
                    || self.active_scrollbar.is_some()
                    || self.active_select()
                {
                    return None;
                }
                Some(MouseInput::Hover {
                    x: ev.column,
                    y: ev.row,
                })
            }
            _ => None,
        }
    }

    fn classify_left_down(
        &mut self,
        ev: MouseEvent,
        map: &HitMap,
        now: Instant,
    ) -> Option<MouseInput> {
        self.active_drag = None;
        self.active_scrollbar = None;
        self.pending_select = None;
        let Some(target) = map.hit(ev.column, ev.row) else {
            self.last_click = None;
            return None;
        };

        if let HitTarget::Scrollbar(scroll_target) = target {
            self.last_click = None;
            self.active_scrollbar = Some(scroll_target);
            return Some(MouseInput::ScrollbarDragStart {
                target: scroll_target,
                y: ev.row,
            });
        }

        if is_selectable_target(target) {
            self.pending_select = Some(PendingSelect {
                target,
                anchor_x: ev.column,
                anchor_y: ev.row,
                active: false,
            });
        }

        if let Some(prev) = self.last_click {
            let within_window = now
                .checked_duration_since(prev.at)
                .is_some_and(|d| d <= Duration::from_millis(DOUBLE_CLICK_MS));
            let same_target = prev.target == target;
            let near_cell = prev.x.abs_diff(ev.column) <= 1 && prev.y.abs_diff(ev.row) <= 1;
            if within_window && same_target && near_cell {
                self.last_click = None;
                return Some(MouseInput::DoubleClick {
                    target,
                    x: ev.column,
                    y: ev.row,
                });
            }
        }

        self.last_click = Some(LastClick {
            target,
            x: ev.column,
            y: ev.row,
            at: now,
        });
        if let HitTarget::Splitter(splitter) = target {
            self.active_drag = Some(splitter);
            return Some(MouseInput::DragStart {
                splitter,
                x: ev.column,
                y: ev.row,
            });
        }
        Some(MouseInput::Click {
            target,
            x: ev.column,
            y: ev.row,
        })
    }

    fn classify_left_drag(&mut self, ev: MouseEvent) -> Option<MouseInput> {
        if self.active_drag.is_some() {
            self.last_click = None;
            Some(MouseInput::DragMove {
                x: ev.column,
                y: ev.row,
            })
        } else if self.active_scrollbar.is_some() {
            Some(MouseInput::ScrollbarDragMove { y: ev.row })
        } else if let Some(ref mut sel) = self.pending_select {
            if !sel.active {
                if ev.column != sel.anchor_x || ev.row != sel.anchor_y {
                    sel.active = true;
                    self.last_click = None;
                    Some(MouseInput::SelectStart {
                        target: sel.target,
                        anchor_x: sel.anchor_x,
                        anchor_y: sel.anchor_y,
                        x: ev.column,
                        y: ev.row,
                    })
                } else {
                    None
                }
            } else {
                Some(MouseInput::SelectMove {
                    x: ev.column,
                    y: ev.row,
                })
            }
        } else {
            None
        }
    }

    fn classify_wheel(&mut self, ev: MouseEvent, map: &HitMap) -> Option<MouseInput> {
        if self.active_drag.is_some() || self.active_scrollbar.is_some() {
            return None;
        }
        let down = matches!(ev.kind, MouseEventKind::ScrollDown);
        if let Some(ref mut sel) = self.pending_select {
            if sel.active {
                return Some(MouseInput::SelectWheel {
                    target: sel.target,
                    start: None,
                    down,
                    x: ev.column,
                    y: ev.row,
                });
            }
            if map.hit(ev.column, ev.row) == Some(sel.target) {
                sel.active = true;
                self.last_click = None;
                return Some(MouseInput::SelectWheel {
                    target: sel.target,
                    start: Some((sel.anchor_x, sel.anchor_y)),
                    down,
                    x: ev.column,
                    y: ev.row,
                });
            }
            self.pending_select = None;
        }
        map.hit(ev.column, ev.row)
            .map(|target| MouseInput::Wheel { target, down })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: MouseEventKind, x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn scrollbar_drag_lifecycle_blocks_wheel_and_never_emits_click_or_double_click() {
        let mut map = HitMap::new();
        map.push(Rect::new(0, 1, 79, 20), HitTarget::LivePane);
        map.push(
            Rect::new(78, 1, 1, 20),
            HitTarget::Scrollbar(ScrollTarget::Translation),
        );

        let mut tracker = MouseTracker::new();
        let t0 = Instant::now();

        // Press on scrollbar column -> ScrollbarDragStart (no Click, no selection).
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::Down(MouseButton::Left), 78, 15),
                &map,
                t0
            ),
            Some(MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 15,
            })
        );
        assert_eq!(tracker.active_scrollbar(), Some(ScrollTarget::Translation));
        assert!(!tracker.active_select());

        // Drag outside scrollbar column still emits ScrollbarDragMove using y.
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::Drag(MouseButton::Left), 10, 8),
                &map,
                t0 + Duration::from_millis(20),
            ),
            Some(MouseInput::ScrollbarDragMove { y: 8 })
        );

        // Wheel events during scrollbar drag are discarded.
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::ScrollUp, 78, 8),
                &map,
                t0 + Duration::from_millis(30),
            ),
            None
        );
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::ScrollDown, 10, 8),
                &map,
                t0 + Duration::from_millis(35),
            ),
            None
        );

        // Release ends scrollbar drag.
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::Up(MouseButton::Left), 10, 8),
                &map,
                t0 + Duration::from_millis(50),
            ),
            Some(MouseInput::ScrollbarDragEnd)
        );
        assert_eq!(tracker.active_scrollbar(), None);

        // Quick second press on the same scrollbar cell still emits ScrollbarDragStart, not DoubleClick.
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::Down(MouseButton::Left), 78, 15),
                &map,
                t0 + Duration::from_millis(80),
            ),
            Some(MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 15,
            })
        );
        tracker.reset();
        assert_eq!(tracker.active_scrollbar(), None);

        // Wheel over scrollbar when not dragging emits Wheel for HitTarget::Scrollbar.
        assert_eq!(
            tracker.classify(
                ev(MouseEventKind::ScrollUp, 78, 10),
                &map,
                t0 + Duration::from_millis(120),
            ),
            Some(MouseInput::Wheel {
                target: HitTarget::Scrollbar(ScrollTarget::Translation),
                down: false,
            })
        );
    }
}
