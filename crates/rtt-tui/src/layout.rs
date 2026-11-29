//! Pure Live-tab pane geometry calculation and splitter drag math (`say-plan` 3.5).
//!
//! This module computes screen rectangles without touching any terminal buffer or TUI state.

use ratatui::layout::Rect;

/// Minimum interior width (in terminal columns) to lay out Translation and Notes side by side.
pub const WIDE_LAYOUT_MIN_WIDTH: u16 = 100;

/// Default Notes width percentage in wide side-by-side layout.
pub const DEFAULT_NOTES_WIDTH_PCT: u8 = 40;

/// Default Notes height percentage in narrow stacked layout.
pub const DEFAULT_NOTES_HEIGHT_PCT: u8 = 35;

/// Default Say pane height percentage.
pub const DEFAULT_SAY_HEIGHT_PCT: u8 = 25;

/// Minimum allowed user-configured percentage (`10..=90`).
pub const PANE_PCT_MIN: u8 = 10;

/// Maximum allowed user-configured percentage (`10..=90`).
pub const PANE_PCT_MAX: u8 = 90;

/// Minimum width of the Translation pane in wide side-by-side layout.
pub const MIN_TRANSLATION_WIDTH: u16 = 30;

/// Minimum height of the Translation pane in any layout.
pub const MIN_TRANSLATION_HEIGHT: u16 = 6;

/// Minimum width of the Notes pane in wide side-by-side layout when customized.
pub const MIN_NOTES_WIDTH: u16 = 24;

/// Minimum height of the Notes pane in narrow stacked layout when customized.
pub const MIN_NOTES_HEIGHT: u16 = 4;

/// Minimum inner height of the Say pane (2 list rows + 1 input row).
pub const MIN_SAY_HEIGHT: u16 = 3;

/// Legacy default minimum width of the Notes pane when no user override is set.
pub const DEFAULT_NOTES_MIN_WIDTH: u16 = 36;

/// Legacy default minimum height of the Notes pane in stacked layout when no user override is set.
pub const DEFAULT_NOTES_MIN_HEIGHT: u16 = 5;

/// Legacy default maximum height of the Notes pane in stacked layout when no user override is set.
pub const DEFAULT_NOTES_MAX_HEIGHT: u16 = 12;

/// Identifies a draggable pane border inside the Live tab (`say-plan` 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Splitter {
    /// Vertical separator (`│`) between Translation and Notes in wide layout.
    NotesWidth,
    /// Horizontal separator (`─ Notes ─`) between Translation and Notes in narrow layout.
    NotesHeight,
    /// Horizontal separator (`─ Say ─`) above the bottom Say pane.
    SayHeight,
}

/// Preferred pane sizes (in percent) for the Live tab (`say-plan` 3.5).
///
/// When a `*_custom` flag is `false`, [`live_layout`] uses the legacy default rule for that pane
/// (40% min 36 columns for Notes width; 35% clamped to 5..=12 rows for Notes height). Once a user
/// drags a splitter or configures a value in `tui.json`, the corresponding `*_custom` flag is
/// `true` and only the hard minimum pane sizes are enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneSizes {
    /// Notes pane width percentage in wide layout (`10..=90`, default `40`).
    pub notes_width_pct: u8,
    /// Notes pane height percentage in narrow layout (`10..=90`, default `35`).
    pub notes_height_pct: u8,
    /// Say pane height percentage (`10..=90`, default `25`).
    pub say_height_pct: u8,
    /// Whether `notes_width_pct` was explicitly customized by the user.
    pub notes_width_custom: bool,
    /// Whether `notes_height_pct` was explicitly customized by the user.
    pub notes_height_custom: bool,
    /// Whether `say_height_pct` was explicitly customized by the user.
    pub say_height_custom: bool,
}

impl Default for PaneSizes {
    fn default() -> Self {
        Self {
            notes_width_pct: DEFAULT_NOTES_WIDTH_PCT,
            notes_height_pct: DEFAULT_NOTES_HEIGHT_PCT,
            say_height_pct: DEFAULT_SAY_HEIGHT_PCT,
            notes_width_custom: false,
            notes_height_custom: false,
            say_height_custom: false,
        }
    }
}

impl PaneSizes {
    /// Builds [`PaneSizes`] from optional user overrides loaded from `tui.json`.
    #[must_use]
    pub fn from_optional(
        notes_width: Option<u8>,
        notes_height: Option<u8>,
        say_height: Option<u8>,
    ) -> Self {
        let mut sizes = Self::default();
        if let Some(pct) = notes_width {
            sizes.set_pct(Splitter::NotesWidth, pct);
        }
        if let Some(pct) = notes_height {
            sizes.set_pct(Splitter::NotesHeight, pct);
        }
        if let Some(pct) = say_height {
            sizes.set_pct(Splitter::SayHeight, pct);
        }
        sizes
    }

    /// Exports only user-customized percentages as `(notes_width, notes_height, say_height)`.
    #[must_use]
    pub const fn to_optional(&self) -> (Option<u8>, Option<u8>, Option<u8>) {
        (
            if self.notes_width_custom {
                Some(self.notes_width_pct)
            } else {
                None
            },
            if self.notes_height_custom {
                Some(self.notes_height_pct)
            } else {
                None
            },
            if self.say_height_custom {
                Some(self.say_height_pct)
            } else {
                None
            },
        )
    }

    /// Updates a single splitter's percentage (clamped to `10..=90`) and marks it customized.
    pub fn set_pct(&mut self, splitter: Splitter, pct: u8) {
        let clamped = pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
        match splitter {
            Splitter::NotesWidth => {
                self.notes_width_pct = clamped;
                self.notes_width_custom = true;
            }
            Splitter::NotesHeight => {
                self.notes_height_pct = clamped;
                self.notes_height_custom = true;
            }
            Splitter::SayHeight => {
                self.say_height_pct = clamped;
                self.say_height_custom = true;
            }
        }
    }

    /// Resets a single splitter back to its default percentage and clears its custom flag.
    pub fn reset_splitter(&mut self, splitter: Splitter) {
        match splitter {
            Splitter::NotesWidth => {
                self.notes_width_pct = DEFAULT_NOTES_WIDTH_PCT;
                self.notes_width_custom = false;
            }
            Splitter::NotesHeight => {
                self.notes_height_pct = DEFAULT_NOTES_HEIGHT_PCT;
                self.notes_height_custom = false;
            }
            Splitter::SayHeight => {
                self.say_height_pct = DEFAULT_SAY_HEIGHT_PCT;
                self.say_height_custom = false;
            }
        }
    }

    /// Returns the stored percentage for `splitter`.
    #[must_use]
    pub const fn pct(&self, splitter: Splitter) -> u8 {
        match splitter {
            Splitter::NotesWidth => self.notes_width_pct,
            Splitter::NotesHeight => self.notes_height_pct,
            Splitter::SayHeight => self.say_height_pct,
        }
    }

    /// Returns `true` if `splitter` currently has a user-customized value.
    #[must_use]
    pub const fn is_custom(&self, splitter: Splitter) -> bool {
        match splitter {
            Splitter::NotesWidth => self.notes_width_custom,
            Splitter::NotesHeight => self.notes_height_custom,
            Splitter::SayHeight => self.say_height_custom,
        }
    }
}

/// Visibility and overlay flags controlling [`live_layout`] (`say-plan` 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveLayoutFlags {
    /// Whether the user wants the Notes pane shown (`notes_pane` preference).
    pub show_notes: bool,
    /// Whether the Say pane is enabled for this layout calculation.
    pub show_say: bool,
    /// Whether the F10 language panel is open (hides Notes in narrow stacked layout).
    pub lang_panel_open: bool,
    /// Whether the reply suggestion drawer is open (hides Notes in narrow stacked layout).
    pub reply_open: bool,
}

impl Default for LiveLayoutFlags {
    fn default() -> Self {
        Self {
            show_notes: true,
            show_say: true,
            lang_panel_open: false,
            reply_open: false,
        }
    }
}

/// Computed Live-tab pane rectangles and draggable splitter regions (`say-plan` 3.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLayout {
    /// Outer interior rectangle of the Translation pane (including its padding/scrollbar columns).
    pub translation: Rect,
    /// Outer interior rectangle of the Notes pane, when visible.
    pub notes: Option<Rect>,
    /// Outer interior rectangle of the Say pane (below its border line), when visible.
    pub say: Option<Rect>,
    /// Active border splitters and their exact screen rectangles.
    pub splitters: Vec<(Rect, Splitter)>,
}

impl LiveLayout {
    /// Finds the screen rectangle for `splitter`, if present in this layout.
    #[must_use]
    pub fn splitter_rect(&self, splitter: Splitter) -> Option<Rect> {
        self.splitters
            .iter()
            .find(|(_, kind)| *kind == splitter)
            .map(|(rect, _)| *rect)
    }
}

/// Computes pane rectangles for the framed Live interior (`say-plan` 3.5).
///
/// - `interior` is the inner frame rectangle inside the outer box borders
///   (`x = left_x + 1`, `y = top_y + 1`, `width = frame_w - 2`, `height = frame_h - 3`).
/// - Wide layout (`interior.width >= 100`): Say spans the full width at the bottom, and the
///   region above Say is split horizontally into `Translation | Notes`.
/// - Narrow layout (`interior.width < 100`): stacked top-to-bottom as `Translation / Notes / Say`.
/// - When vertical space is tight, Notes is hidden first, then Say if Translation cannot receive
///   [`MIN_TRANSLATION_HEIGHT`] (6 rows).
#[must_use]
pub fn live_layout(interior: Rect, prefs: &PaneSizes, flags: LiveLayoutFlags) -> LiveLayout {
    if interior.width == 0 || interior.height == 0 {
        return LiveLayout {
            translation: interior,
            notes: None,
            say: None,
            splitters: Vec::new(),
        };
    }

    let mut splitters = Vec::with_capacity(2);
    let (upper_h, say, say_splitter) = compute_say_slice(interior, prefs, flags.show_say);

    let upper_rect = Rect::new(interior.x, interior.y, interior.width, upper_h);
    let (translation, notes, notes_splitter) = if interior.width >= WIDE_LAYOUT_MIN_WIDTH {
        compute_wide_upper(upper_rect, prefs, flags.show_notes)
    } else {
        let allow_notes = flags.show_notes && !flags.lang_panel_open && !flags.reply_open;
        compute_narrow_upper(upper_rect, prefs, allow_notes)
    };

    if let Some(s) = notes_splitter {
        splitters.push(s);
    }
    if let Some(s) = say_splitter {
        splitters.push(s);
    }

    LiveLayout {
        translation,
        notes,
        say,
        splitters,
    }
}

/// Converts a pointer coordinate `(x, y)` during a splitter drag into a clamped percentage
/// (`10..=90`) suitable for [`PaneSizes::set_pct`].
///
/// Returns `None` if `interior` is too small for the requested splitter to exist.
#[must_use]
pub fn drag_splitter_pct(
    splitter: Splitter,
    interior: Rect,
    prefs: &PaneSizes,
    flags: LiveLayoutFlags,
    x: u16,
    y: u16,
) -> Option<u8> {
    if interior.width == 0 || interior.height == 0 {
        return None;
    }

    match splitter {
        Splitter::NotesWidth => {
            if interior.width < WIDE_LAYOUT_MIN_WIDTH {
                return None;
            }
            let max_notes_w = interior
                .width
                .saturating_sub(MIN_TRANSLATION_WIDTH.saturating_add(1));
            if max_notes_w < MIN_NOTES_WIDTH {
                return None;
            }
            let right_edge = interior.x.saturating_add(interior.width);
            let raw_w = right_edge.saturating_sub(x.saturating_add(1));
            let clamped_w = raw_w.clamp(MIN_NOTES_WIDTH, max_notes_w);
            Some(cells_to_pct(clamped_w, interior.width))
        }
        Splitter::SayHeight => {
            let min_total = MIN_TRANSLATION_HEIGHT
                .saturating_add(1)
                .saturating_add(MIN_SAY_HEIGHT);
            if interior.height < min_total {
                return None;
            }
            let max_say_h = interior
                .height
                .saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
            let bottom_edge = interior.y.saturating_add(interior.height);
            let raw_h = bottom_edge.saturating_sub(y.saturating_add(1));
            let clamped_h = raw_h.clamp(MIN_SAY_HEIGHT, max_say_h);
            Some(cells_to_pct(clamped_h, interior.height))
        }
        Splitter::NotesHeight => {
            if interior.width >= WIDE_LAYOUT_MIN_WIDTH {
                return None;
            }
            let (upper_h, _, _) = compute_say_slice(interior, prefs, flags.show_say);
            let min_total = MIN_TRANSLATION_HEIGHT
                .saturating_add(1)
                .saturating_add(MIN_NOTES_HEIGHT);
            if upper_h < min_total {
                return None;
            }
            let max_notes_h = upper_h.saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
            let upper_bottom = interior.y.saturating_add(upper_h);
            let raw_h = upper_bottom.saturating_sub(y.saturating_add(1));
            let clamped_h = raw_h.clamp(MIN_NOTES_HEIGHT, max_notes_h);
            Some(cells_to_pct(clamped_h, upper_h))
        }
    }
}

fn compute_say_slice(
    interior: Rect,
    prefs: &PaneSizes,
    show_say: bool,
) -> (u16, Option<Rect>, Option<(Rect, Splitter)>) {
    let min_needed = MIN_TRANSLATION_HEIGHT
        .saturating_add(1)
        .saturating_add(MIN_SAY_HEIGHT);
    if !show_say || interior.height < min_needed {
        return (interior.height, None, None);
    }

    let pct = prefs.say_height_pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
    let desired = ((usize::from(interior.height) * usize::from(pct)) / 100) as u16;
    let max_say_h = interior
        .height
        .saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
    let say_h = desired.clamp(MIN_SAY_HEIGHT, max_say_h);
    let upper_h = interior.height.saturating_sub(say_h.saturating_add(1));
    let sep_y = interior.y.saturating_add(upper_h);
    let say_rect = Rect::new(interior.x, sep_y.saturating_add(1), interior.width, say_h);
    let splitter = (
        Rect::new(interior.x, sep_y, interior.width, 1),
        Splitter::SayHeight,
    );
    (upper_h, Some(say_rect), Some(splitter))
}

fn compute_wide_upper(
    upper: Rect,
    prefs: &PaneSizes,
    show_notes: bool,
) -> (Rect, Option<Rect>, Option<(Rect, Splitter)>) {
    if !show_notes {
        return (upper, None, None);
    }

    let max_notes_w = upper
        .width
        .saturating_sub(MIN_TRANSLATION_WIDTH.saturating_add(1));
    if max_notes_w < MIN_NOTES_WIDTH {
        return (upper, None, None);
    }

    let notes_w = if prefs.notes_width_custom {
        let pct = prefs.notes_width_pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
        let desired = ((usize::from(upper.width) * usize::from(pct)) / 100) as u16;
        desired.clamp(MIN_NOTES_WIDTH, max_notes_w)
    } else {
        let legacy = ((usize::from(upper.width) * usize::from(DEFAULT_NOTES_WIDTH_PCT)) / 100)
            .max(usize::from(DEFAULT_NOTES_MIN_WIDTH)) as u16;
        legacy.min(max_notes_w)
    };

    let trans_w = upper.width.saturating_sub(notes_w.saturating_add(1));
    let sep_x = upper.x.saturating_add(trans_w);
    let translation = Rect::new(upper.x, upper.y, trans_w, upper.height);
    let notes = Rect::new(sep_x.saturating_add(1), upper.y, notes_w, upper.height);
    let splitter = (
        Rect::new(sep_x, upper.y, 1, upper.height),
        Splitter::NotesWidth,
    );
    (translation, Some(notes), Some(splitter))
}

fn compute_narrow_upper(
    upper: Rect,
    prefs: &PaneSizes,
    allow_notes: bool,
) -> (Rect, Option<Rect>, Option<(Rect, Splitter)>) {
    if !allow_notes {
        return (upper, None, None);
    }

    let notes_h = if prefs.notes_height_custom {
        let min_needed = MIN_TRANSLATION_HEIGHT
            .saturating_add(1)
            .saturating_add(MIN_NOTES_HEIGHT);
        if upper.height < min_needed {
            return (upper, None, None);
        }
        let pct = prefs.notes_height_pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
        let desired = ((usize::from(upper.height) * usize::from(pct)) / 100) as u16;
        let max_notes_h = upper
            .height
            .saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
        desired.clamp(MIN_NOTES_HEIGHT, max_notes_h)
    } else {
        let legacy = (((usize::from(upper.height) * usize::from(DEFAULT_NOTES_HEIGHT_PCT)) / 100)
            as u16)
            .clamp(DEFAULT_NOTES_MIN_HEIGHT, DEFAULT_NOTES_MAX_HEIGHT);
        let live_h = upper.height.saturating_sub(legacy.saturating_add(1));
        if live_h < MIN_TRANSLATION_HEIGHT {
            return (upper, None, None);
        }
        legacy
    };

    let trans_h = upper.height.saturating_sub(notes_h.saturating_add(1));
    let sep_y = upper.y.saturating_add(trans_h);
    let translation = Rect::new(upper.x, upper.y, upper.width, trans_h);
    let notes = Rect::new(upper.x, sep_y.saturating_add(1), upper.width, notes_h);
    let splitter = (
        Rect::new(upper.x, sep_y, upper.width, 1),
        Splitter::NotesHeight,
    );
    (translation, Some(notes), Some(splitter))
}

fn cells_to_pct(cells: u16, total: u16) -> u8 {
    if total == 0 {
        return PANE_PCT_MIN;
    }
    let rounded = (u32::from(cells) * 100 + u32::from(total) / 2) / u32::from(total);
    let pct = rounded.min(u32::from(u8::MAX)) as u8;
    pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX)
}
