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

/// Default Summary sub-pane height percentage inside Notes in wide layout (`notesplit-plan` 3.1).
pub const DEFAULT_SUMMARY_HEIGHT_PCT: u8 = 50;

/// Default Summary sub-pane width percentage inside Notes in narrow layout (`notesplit-plan` 3.1).
pub const DEFAULT_SUMMARY_WIDTH_PCT: u8 = 50;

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

/// Height (in terminal rows) of the bottom Live timeline bar (`timeline-plan` T-1).
pub const TIMELINE_HEIGHT: u16 = 1;

/// Minimum height of a Notes sub-pane in wide layout (Summary includes its top divider/header row).
pub const MIN_NOTES_SUB_HEIGHT: u16 = 3;

/// Header rows reserved in the wide-layout key points sub-pane (title + spacer, or stacked title + export).
pub const NOTES_WIDE_HEADER_LINES: u16 = 2;

/// Minimum height of the key points sub-pane in wide layout (`NOTES_WIDE_HEADER_LINES + 2`).
pub const MIN_KEYNOTES_SUB_HEIGHT: u16 = NOTES_WIDE_HEADER_LINES + 2;

/// Minimum width of each Notes sub-pane in narrow layout (`notesplit-plan` 3.1).
pub const MIN_NOTES_SUB_WIDTH: u16 = 24;

/// Legacy default minimum width of the Notes pane when no user override is set.
pub const DEFAULT_NOTES_MIN_WIDTH: u16 = 36;

/// Legacy default minimum height of the Notes pane in stacked layout when no user override is set.
pub const DEFAULT_NOTES_MIN_HEIGHT: u16 = 5;

/// Legacy default maximum height of the Notes pane in stacked layout when no user override is set.
pub const DEFAULT_NOTES_MAX_HEIGHT: u16 = 12;

/// Identifies a draggable pane border inside the Live tab (`say-plan` 3.5, `notesplit-plan` 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Splitter {
    /// Vertical separator (`│`) between Translation and Notes in wide layout.
    NotesWidth,
    /// Horizontal separator (`─ Notes ─`) between Translation and Notes in narrow layout.
    NotesHeight,
    /// Horizontal separator (`─ Say ─`) above the bottom Say pane.
    SayHeight,
    /// Wide layout: horizontal separator inside Notes between key points (top) and summary (bottom).
    /// The first row of the summary sub-pane is this divider line.
    SummaryHeight,
    /// Narrow layout: vertical separator (`│`) inside Notes between key points (left) and summary (right).
    SummaryWidth,
}

/// Five optional user-customized pane percentages:
/// `(notes_width, notes_height, say_height, summary_height, summary_width)`.
pub type OptionalPaneSizes = (Option<u8>, Option<u8>, Option<u8>, Option<u8>, Option<u8>);

/// Preferred pane sizes (in percent) for the Live tab (`say-plan` 3.5, `notesplit-plan` 3.1).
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
    /// Summary sub-pane height percentage inside Notes in wide layout (`10..=90`, default `50`).
    pub summary_height_pct: u8,
    /// Summary sub-pane width percentage inside Notes in narrow layout (`10..=90`, default `50`).
    pub summary_width_pct: u8,
    /// Whether `notes_width_pct` was explicitly customized by the user.
    pub notes_width_custom: bool,
    /// Whether `notes_height_pct` was explicitly customized by the user.
    pub notes_height_custom: bool,
    /// Whether `say_height_pct` was explicitly customized by the user.
    pub say_height_custom: bool,
    /// Whether `summary_height_pct` was explicitly customized by the user.
    pub summary_height_custom: bool,
    /// Whether `summary_width_pct` was explicitly customized by the user.
    pub summary_width_custom: bool,
}

impl Default for PaneSizes {
    fn default() -> Self {
        Self {
            notes_width_pct: DEFAULT_NOTES_WIDTH_PCT,
            notes_height_pct: DEFAULT_NOTES_HEIGHT_PCT,
            say_height_pct: DEFAULT_SAY_HEIGHT_PCT,
            summary_height_pct: DEFAULT_SUMMARY_HEIGHT_PCT,
            summary_width_pct: DEFAULT_SUMMARY_WIDTH_PCT,
            notes_width_custom: false,
            notes_height_custom: false,
            say_height_custom: false,
            summary_height_custom: false,
            summary_width_custom: false,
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
        summary_height: Option<u8>,
        summary_width: Option<u8>,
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
        if let Some(pct) = summary_height {
            sizes.set_pct(Splitter::SummaryHeight, pct);
        }
        if let Some(pct) = summary_width {
            sizes.set_pct(Splitter::SummaryWidth, pct);
        }
        sizes
    }

    /// Exports only user-customized percentages as
    /// `(notes_width, notes_height, say_height, summary_height, summary_width)`.
    #[must_use]
    pub const fn to_optional(&self) -> OptionalPaneSizes {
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
            if self.summary_height_custom {
                Some(self.summary_height_pct)
            } else {
                None
            },
            if self.summary_width_custom {
                Some(self.summary_width_pct)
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
            Splitter::SummaryHeight => {
                self.summary_height_pct = clamped;
                self.summary_height_custom = true;
            }
            Splitter::SummaryWidth => {
                self.summary_width_pct = clamped;
                self.summary_width_custom = true;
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
            Splitter::SummaryHeight => {
                self.summary_height_pct = DEFAULT_SUMMARY_HEIGHT_PCT;
                self.summary_height_custom = false;
            }
            Splitter::SummaryWidth => {
                self.summary_width_pct = DEFAULT_SUMMARY_WIDTH_PCT;
                self.summary_width_custom = false;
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
            Splitter::SummaryHeight => self.summary_height_pct,
            Splitter::SummaryWidth => self.summary_width_pct,
        }
    }

    /// Returns `true` if `splitter` currently has a user-customized value.
    #[must_use]
    pub const fn is_custom(&self, splitter: Splitter) -> bool {
        match splitter {
            Splitter::NotesWidth => self.notes_width_custom,
            Splitter::NotesHeight => self.notes_height_custom,
            Splitter::SayHeight => self.say_height_custom,
            Splitter::SummaryHeight => self.summary_height_custom,
            Splitter::SummaryWidth => self.summary_width_custom,
        }
    }
}

/// Result of splitting the Live Notes pane into key points and summary sub-panes (`notesplit-plan` 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotesSplit {
    /// Upper (wide) or left (narrow) sub-pane containing header and key points, or the full Notes
    /// rectangle when unsplit.
    pub keynotes: Rect,
    /// Lower (wide, first row is the divider line) or right (narrow) summary sub-pane; `None` when
    /// the Notes pane is not split.
    pub summary: Option<Rect>,
    /// Active inner splitter rectangle and kind when the Notes pane is split.
    pub splitter: Option<(Rect, Splitter)>,
}

impl NotesSplit {
    /// Returns an unsplit [`NotesSplit`] covering `notes` as a single pane.
    #[must_use]
    pub const fn unsplit(notes: Rect) -> Self {
        Self {
            keynotes: notes,
            summary: None,
            splitter: None,
        }
    }
}

/// Splits the Notes pane outer rectangle into key points and summary sub-panes (`notesplit-plan` 3.1–3.2).
///
/// - `notes`: outer rectangle of the Notes pane from [`live_layout`].
/// - `wide`: `true` when Translation and Notes are side-by-side (splits vertically into key points
///   above summary); `false` when stacked (splits horizontally with a 1-column `│` separator).
/// - `has_summary`: `true` when the visible note's summary or brief review state is not `Idle`.
/// - Returns an unsplit [`NotesSplit`] (`summary: None`) when `has_summary` is `false` or when
///   `notes` is too small to satisfy both sub-pane minimums.
#[must_use]
pub fn notes_split(notes: Rect, wide: bool, has_summary: bool, prefs: &PaneSizes) -> NotesSplit {
    notes_split_with_header(notes, wide, has_summary, NOTES_WIDE_HEADER_LINES, prefs)
}

/// Like [`notes_split`], allowing callers or tests to specify the wide-layout header row count
/// used to compute the key points sub-pane minimum height (`max(MIN_NOTES_SUB_HEIGHT, header_lines + 2)`).
#[must_use]
pub fn notes_split_with_header(
    notes: Rect,
    wide: bool,
    has_summary: bool,
    header_lines: u16,
    prefs: &PaneSizes,
) -> NotesSplit {
    if !has_summary || notes.width == 0 || notes.height == 0 {
        return NotesSplit::unsplit(notes);
    }

    if wide {
        let min_keynotes_h = MIN_NOTES_SUB_HEIGHT.max(header_lines.saturating_add(2));
        let min_total = min_keynotes_h.saturating_add(MIN_NOTES_SUB_HEIGHT);
        if notes.height < min_total {
            return NotesSplit::unsplit(notes);
        }

        let pct = prefs.summary_height_pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
        let desired = ((usize::from(notes.height) * usize::from(pct) + 50) / 100) as u16;
        let max_summary_h = notes.height.saturating_sub(min_keynotes_h);
        let summary_h = desired.clamp(MIN_NOTES_SUB_HEIGHT, max_summary_h);
        let keynotes_h = notes.height.saturating_sub(summary_h);
        let summary_y = notes.y.saturating_add(keynotes_h);

        NotesSplit {
            keynotes: Rect::new(notes.x, notes.y, notes.width, keynotes_h),
            summary: Some(Rect::new(notes.x, summary_y, notes.width, summary_h)),
            splitter: Some((
                Rect::new(notes.x, summary_y, notes.width, 1),
                Splitter::SummaryHeight,
            )),
        }
    } else {
        let min_total = MIN_NOTES_SUB_WIDTH.saturating_mul(2).saturating_add(1);
        if notes.width < min_total {
            return NotesSplit::unsplit(notes);
        }

        let avail_w = notes.width.saturating_sub(1);
        let pct = prefs.summary_width_pct.clamp(PANE_PCT_MIN, PANE_PCT_MAX);
        let desired = ((usize::from(avail_w) * usize::from(pct) + 50) / 100) as u16;
        let max_summary_w = avail_w.saturating_sub(MIN_NOTES_SUB_WIDTH);
        let summary_w = desired.clamp(MIN_NOTES_SUB_WIDTH, max_summary_w);
        let keynotes_w = avail_w.saturating_sub(summary_w);
        let sep_x = notes.x.saturating_add(keynotes_w);

        NotesSplit {
            keynotes: Rect::new(notes.x, notes.y, keynotes_w, notes.height),
            summary: Some(Rect::new(
                sep_x.saturating_add(1),
                notes.y,
                summary_w,
                notes.height,
            )),
            splitter: Some((
                Rect::new(sep_x, notes.y, 1, notes.height),
                Splitter::SummaryWidth,
            )),
        }
    }
}

/// Visibility and overlay flags controlling [`live_layout`] (`say-plan` 3.5, `notesplit-plan` 3.1).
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
    /// Whether the visible note has a non-idle summary or brief review (`notesplit-plan` 3.1).
    pub has_summary: bool,
}

impl Default for LiveLayoutFlags {
    fn default() -> Self {
        Self {
            show_notes: true,
            show_say: true,
            lang_panel_open: false,
            reply_open: false,
            has_summary: false,
        }
    }
}

/// Computed Live-tab pane rectangles and draggable splitter regions (`say-plan` 3.5, `notesplit-plan` 3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLayout {
    /// Outer interior rectangle of the Translation pane (including its padding/scrollbar columns).
    pub translation: Rect,
    /// Outer interior rectangle of the Notes pane, when visible.
    pub notes: Option<Rect>,
    /// Key points / summary split inside [`Self::notes`], when Notes is visible.
    pub notes_split: Option<NotesSplit>,
    /// Outer interior rectangle of the Say pane (below its border line), when visible.
    pub say: Option<Rect>,
    /// Bottom 1-row timeline bar inside the Live interior, when visible (`timeline-plan` C0-4).
    pub timeline: Option<Rect>,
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
            notes_split: None,
            say: None,
            timeline: None,
            splitters: Vec::new(),
        };
    }

    let mut splitters = Vec::with_capacity(3);
    let (body, timeline) = compute_timeline_slice(interior, flags.show_say);
    let (upper_h, say, say_splitter) = compute_say_slice(body, prefs, flags.show_say);

    let upper_rect = Rect::new(body.x, body.y, body.width, upper_h);
    let is_wide = body.width >= WIDE_LAYOUT_MIN_WIDTH;
    let (translation, notes, notes_splitter) = if is_wide {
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

    let split = notes.map(|notes_rect| notes_split(notes_rect, is_wide, flags.has_summary, prefs));
    if let Some(s) = split.and_then(|ns| ns.splitter) {
        splitters.push(s);
    }

    LiveLayout {
        translation,
        notes,
        notes_split: split,
        say,
        timeline,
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
            let (body, _) = compute_timeline_slice(interior, flags.show_say);
            let min_total = MIN_TRANSLATION_HEIGHT
                .saturating_add(1)
                .saturating_add(MIN_SAY_HEIGHT);
            if body.height < min_total {
                return None;
            }
            let max_say_h = body
                .height
                .saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
            let bottom_edge = body.y.saturating_add(body.height);
            let raw_h = bottom_edge.saturating_sub(y.saturating_add(1));
            let clamped_h = raw_h.clamp(MIN_SAY_HEIGHT, max_say_h);
            Some(cells_to_pct(clamped_h, body.height))
        }
        Splitter::NotesHeight => {
            if interior.width >= WIDE_LAYOUT_MIN_WIDTH {
                return None;
            }
            let (body, _) = compute_timeline_slice(interior, flags.show_say);
            let (upper_h, _, _) = compute_say_slice(body, prefs, flags.show_say);
            let min_total = MIN_TRANSLATION_HEIGHT
                .saturating_add(1)
                .saturating_add(MIN_NOTES_HEIGHT);
            if upper_h < min_total {
                return None;
            }
            let max_notes_h = upper_h.saturating_sub(MIN_TRANSLATION_HEIGHT.saturating_add(1));
            let upper_bottom = body.y.saturating_add(upper_h);
            let raw_h = upper_bottom.saturating_sub(y.saturating_add(1));
            let clamped_h = raw_h.clamp(MIN_NOTES_HEIGHT, max_notes_h);
            Some(cells_to_pct(clamped_h, upper_h))
        }
        Splitter::SummaryHeight => {
            if interior.width < WIDE_LAYOUT_MIN_WIDTH || !flags.has_summary {
                return None;
            }
            let (body, _) = compute_timeline_slice(interior, flags.show_say);
            let (upper_h, _, _) = compute_say_slice(body, prefs, flags.show_say);
            let upper = Rect::new(body.x, body.y, body.width, upper_h);
            let (_, Some(notes), _) = compute_wide_upper(upper, prefs, flags.show_notes) else {
                return None;
            };
            let min_total = MIN_KEYNOTES_SUB_HEIGHT.saturating_add(MIN_NOTES_SUB_HEIGHT);
            if notes.height < min_total {
                return None;
            }
            let max_summary_h = notes.height.saturating_sub(MIN_KEYNOTES_SUB_HEIGHT);
            let notes_bottom = notes.y.saturating_add(notes.height);
            let raw_h = notes_bottom.saturating_sub(y);
            let clamped_h = raw_h.clamp(MIN_NOTES_SUB_HEIGHT, max_summary_h);
            Some(cells_to_pct(clamped_h, notes.height))
        }
        Splitter::SummaryWidth => {
            if interior.width >= WIDE_LAYOUT_MIN_WIDTH || !flags.has_summary {
                return None;
            }
            let (body, _) = compute_timeline_slice(interior, flags.show_say);
            let (upper_h, _, _) = compute_say_slice(body, prefs, flags.show_say);
            let upper = Rect::new(body.x, body.y, body.width, upper_h);
            let allow_notes = flags.show_notes && !flags.lang_panel_open && !flags.reply_open;
            let (_, Some(notes), _) = compute_narrow_upper(upper, prefs, allow_notes) else {
                return None;
            };
            let min_total = MIN_NOTES_SUB_WIDTH.saturating_mul(2).saturating_add(1);
            if notes.width < min_total {
                return None;
            }
            let avail_w = notes.width.saturating_sub(1);
            let max_summary_w = avail_w.saturating_sub(MIN_NOTES_SUB_WIDTH);
            let right_edge = notes.x.saturating_add(notes.width);
            let raw_w = right_edge.saturating_sub(x.saturating_add(1));
            let clamped_w = raw_w.clamp(MIN_NOTES_SUB_WIDTH, max_summary_w);
            Some(cells_to_pct(clamped_w, avail_w))
        }
    }
}

/// Reserves the bottom 1-row timeline bar inside `interior` when height permits (`timeline-plan` T-1).
///
/// Hiding priority when vertical space shrinks: Notes first (handled in `compute_narrow_upper`),
/// then Timeline, then Say.
fn compute_timeline_slice(interior: Rect, show_say: bool) -> (Rect, Option<Rect>) {
    let min_needed = if show_say {
        MIN_TRANSLATION_HEIGHT
            .saturating_add(1)
            .saturating_add(MIN_SAY_HEIGHT)
            .saturating_add(TIMELINE_HEIGHT)
    } else {
        MIN_TRANSLATION_HEIGHT.saturating_add(TIMELINE_HEIGHT)
    };
    if interior.height < min_needed {
        return (interior, None);
    }
    let body_h = interior.height.saturating_sub(TIMELINE_HEIGHT);
    let body = Rect::new(interior.x, interior.y, interior.width, body_h);
    let timeline = Rect::new(
        interior.x,
        interior.y.saturating_add(body_h),
        interior.width,
        TIMELINE_HEIGHT,
    );
    (body, Some(timeline))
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
