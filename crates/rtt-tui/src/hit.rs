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
    /// Row index inside a model or export destination picker (or onboarding model picker).
    PickerRow(usize),
    /// Draggable pane border splitter in the Live tab (`say-plan` 3.5).
    Splitter(Splitter),
    /// Live Say pane area (input line, empty list, or divider; focus on click, scroll on wheel).
    SayPane,
    /// Translated entry index inside the Live Say list (click copies translation, wheel scrolls).
    SayEntry(usize),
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
}

impl MouseInput {
    /// Returns the [`HitTarget`] associated with this mouse gesture, or `None` for
    /// drag continuation/completion gestures (`DragMove`, `DragEnd`).
    #[must_use]
    pub const fn target(self) -> Option<HitTarget> {
        match self {
            Self::Click { target, .. }
            | Self::DoubleClick { target, .. }
            | Self::Wheel { target, .. } => Some(target),
            Self::DragStart { splitter, .. } => Some(HitTarget::Splitter(splitter)),
            Self::DragMove { .. } | Self::DragEnd => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LastClick {
    target: HitTarget,
    x: u16,
    y: u16,
    at: Instant,
}

/// Turns raw crossterm [`MouseEvent`]s into [`MouseInput`] gestures (M-2, double-click timing,
/// splitter drag tracking).
#[derive(Debug, Default)]
pub struct MouseTracker {
    last_click: Option<LastClick>,
    active_drag: Option<Splitter>,
}

impl MouseTracker {
    /// Creates a fresh mouse tracker with no recorded prior click or active drag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears recorded double-click history and any in-progress splitter drag.
    pub fn reset(&mut self) {
        self.last_click = None;
        self.active_drag = None;
    }

    /// Returns the splitter currently being dragged, if any.
    #[must_use]
    pub const fn active_drag(&self) -> Option<Splitter> {
        self.active_drag
    }

    /// Classifies `ev` against `map` at timestamp `now` according to M-2 and `say-plan` 3.5 rules:
    /// - Ignores any event with `Shift`, `Ctrl`, or `Alt` modifiers held.
    /// - Ignores right/middle buttons, hover moves, horizontal scroll, and non-drag release/drag.
    /// - Pressing left button on [`HitTarget::Splitter`] emits [`MouseInput::DragStart`] and
    ///   tracks subsequent left-button drags (even outside the splitter rect) as
    ///   [`MouseInput::DragMove`] until left-button release emits [`MouseInput::DragEnd`].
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
            MouseEventKind::Down(MouseButton::Left) => {
                self.active_drag = None;
                let Some(target) = map.hit(ev.column, ev.row) else {
                    self.last_click = None;
                    return None;
                };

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
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.active_drag.is_some() {
                    self.last_click = None;
                    Some(MouseInput::DragMove {
                        x: ev.column,
                        y: ev.row,
                    })
                } else {
                    None
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.active_drag.take().is_some() {
                    Some(MouseInput::DragEnd)
                } else {
                    None
                }
            }
            MouseEventKind::ScrollUp => {
                if self.active_drag.is_some() {
                    return None;
                }
                map.hit(ev.column, ev.row).map(|target| MouseInput::Wheel {
                    target,
                    down: false,
                })
            }
            MouseEventKind::ScrollDown => {
                if self.active_drag.is_some() {
                    return None;
                }
                map.hit(ev.column, ev.row)
                    .map(|target| MouseInput::Wheel { target, down: true })
            }
            _ => None,
        }
    }
}
