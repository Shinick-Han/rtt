//! `Ctrl+S` Live save range selection panel (`keep-plan` 3.4).

use rtt_core::{SaveOutcome, SaveRange, Timestamp};

use crate::chrome::hints::{
    border_hint_segments_to_spans, select_hint_candidate_or_shortest, HintSegment,
};
use crate::chrome::StyledSpanLine;
use crate::keymap::KeyContext;
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width};

/// Notice shown when a save range contains no transcript entries (`keep-plan` 3.4).
pub const SAVE_EMPTY_TEXT: &str = "Nothing to save in that range";

/// One selectable range option inside the Live save panel (`keep-plan` 3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOption {
    /// Display label rendered in the save panel.
    pub label: String,
    /// Save range dispatched in [`rtt_core::UiCommand::SaveLive`] when confirmed.
    pub range: SaveRange,
}

/// Open state of the `Ctrl+S` Live save panel (`keep-plan` 3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePanelState {
    /// Available save range options in display order.
    pub options: Vec<SaveOption>,
    /// Index of the currently highlighted option (`0..options.len()`).
    pub selected: usize,
}

impl SavePanelState {
    /// Creates a new save panel with the standard 5 range options (`keep-plan` 3.4).
    #[must_use]
    pub fn new() -> Self {
        Self::with_selection(None)
    }

    /// Creates a new save panel, prepending `Selection (N lines)` as the default top option when
    /// `selection` is `Some((from, to, lines))` (`keep-plan` 3.4).
    #[must_use]
    pub fn with_selection(selection: Option<(Timestamp, Timestamp, usize)>) -> Self {
        let mut options = Vec::with_capacity(6);
        if let Some((from, to, lines)) = selection {
            options.push(SaveOption {
                label: format!("Selection ({lines} lines)"),
                range: SaveRange::Between { from, to },
            });
        }
        options.extend([
            SaveOption {
                label: "Last 10 minutes".to_string(),
                range: SaveRange::LastMinutes(10),
            },
            SaveOption {
                label: "Last 30 minutes".to_string(),
                range: SaveRange::LastMinutes(30),
            },
            SaveOption {
                label: "Last hour".to_string(),
                range: SaveRange::LastMinutes(60),
            },
            SaveOption {
                label: "Since last clear".to_string(),
                range: SaveRange::SinceClear,
            },
            SaveOption {
                label: "Today".to_string(),
                range: SaveRange::Today,
            },
        ]);
        Self {
            options,
            selected: 0,
        }
    }

    /// Moves the highlighted option up (`forward == false`) or down (`forward == true`),
    /// returning `true` when the selection changed.
    pub fn move_selection(&mut self, forward: bool) -> bool {
        if self.options.is_empty() {
            return false;
        }
        let next = if forward {
            (self.selected + 1).min(self.options.len() - 1)
        } else {
            self.selected.saturating_sub(1)
        };
        let changed = next != self.selected;
        self.selected = next;
        changed
    }

    /// Selects option `idx` if within bounds, returning `true` when the selection changed.
    pub fn select(&mut self, idx: usize) -> bool {
        if idx >= self.options.len() {
            return false;
        }
        let changed = self.selected != idx;
        self.selected = idx;
        changed
    }

    /// Returns the [`SaveRange`] of the currently highlighted option.
    #[must_use]
    pub fn selected_range(&self) -> Option<SaveRange> {
        self.options.get(self.selected).map(|opt| opt.range)
    }
}

impl Default for SavePanelState {
    fn default() -> Self {
        Self::new()
    }
}

/// Formats a [`SaveOutcome`] into `(alert_text, is_error)` (`keep-plan` 3.4).
#[must_use]
pub fn format_save_outcome(outcome: &SaveOutcome) -> (String, bool) {
    match outcome {
        SaveOutcome::Saved { path, lines } => (format!("Saved {lines} lines to {path}"), false),
        SaveOutcome::Empty => (SAVE_EMPTY_TEXT.to_string(), false),
        SaveOutcome::Failed { message } => (message.clone(), true),
    }
}

/// Builds the renderable styled lines and inline hint segments for the `Ctrl+S` save panel,
/// styled identically to the F10 language panel (`keep-plan` 3.4).
pub(crate) fn build_save_panel_lines(
    panel: &SavePanelState,
    width: usize,
    theme: Theme,
) -> (Vec<StyledSpanLine>, Vec<HintSegment>) {
    if width == 0 {
        return (Vec::new(), Vec::new());
    }

    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();
    let rule = theme.rule();

    let mut out: Vec<StyledSpanLine> = Vec::with_capacity(panel.options.len() + 3);
    let title = " Save ";
    let title_w = display_width(title);
    if width >= title_w.saturating_add(2) {
        let rem = width.saturating_sub(title_w.saturating_add(1));
        out.push(vec![
            ("─".to_string(), rule),
            (title.to_string(), muted),
            ("─".repeat(rem), rule),
        ]);
    } else {
        out.push(vec![("─".repeat(width), rule)]);
    }

    let label_max = width.saturating_sub(2);
    for (idx, opt) in panel.options.iter().enumerate() {
        let is_sel = idx == panel.selected;
        let prefix = if is_sel { "> " } else { "  " };
        let style = if is_sel { primary_bold } else { body };
        let label = truncate_to_width(&opt.label, label_max);
        out.push(vec![(prefix.to_string(), style), (label, style)]);
    }

    out.push(Vec::new());

    let chosen = select_hint_candidate_or_shortest(KeyContext::LiveSave, width, width);
    out.push(border_hint_segments_to_spans(&chosen, theme));

    (out, chosen)
}
