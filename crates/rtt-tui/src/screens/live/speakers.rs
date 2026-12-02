//! Live speaker voices (M3): turn-change speaker headers and the `p` speaker naming popup.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use rtt_core::{Speaker, SpeakerSummary, Timestamp, UiCommand};
use rtt_uicommon::format::FormattedRow;

use crate::chrome::{render_span_lines, StyledSpanLine};
use crate::screens::live::memo_input::{render_prompted_input_row, MemoInputState};
use crate::state::{TuiAction, TuiState};
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width};

/// Notice shown when `p` is pressed before any remote speaker was detected (M3).
pub const NO_SPEAKERS_NOTICE: &str = "No remote speakers detected yet.";

/// Speakers listed at once in the popup.
const MAX_LISTED: usize = 6;

/// Open state of the `p` speaker naming popup (M3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpeakerPopupState {
    /// Index into the live speaker list (`0` = most recent remote speaker).
    pub(crate) selected: usize,
    /// Name editor, shared with the inline memo input.
    pub(crate) input: MemoInputState,
}

impl SpeakerPopupState {
    /// Selects `selected`, pre-filling a tentative match's name so `p` then `Enter` confirms it.
    fn select(speakers: &[SpeakerSummary], selected: usize) -> Self {
        let mut input = MemoInputState::new_add(Timestamp::from_millis(0));
        if let Some(speaker) = speakers.get(selected).filter(|s| s.tentative) {
            input.paste(speaker.label.trim_end_matches('?'));
        }
        Self { selected, input }
    }
}

/// Returns the header label drawn above `rows[idx]`: the other-side speaker label when it
/// differs from the previous row's label (a turn change), `None` otherwise.
pub(crate) fn speaker_header(rows: &[FormattedRow], idx: usize) -> Option<&str> {
    let row = rows.get(idx)?;
    let label = row.speaker_label.as_deref()?;
    if row.speaker == Some(Speaker::Me) {
        return None;
    }
    let prev = idx
        .checked_sub(1)
        .and_then(|i| rows[i].speaker_label.as_deref());
    (prev != Some(label)).then_some(label)
}

/// Muted accent color for a speaker header, picked from the name so it stays stable.
pub(crate) fn speaker_style(label: &str, theme: Theme) -> Style {
    const DARK: [(u8, u8, u8); 6] = [
        (0x7f, 0xb3, 0xd5),
        (0x8f, 0xc9, 0x9b),
        (0xd8, 0xb0, 0x6a),
        (0xc9, 0x95, 0xc9),
        (0x6f, 0xc3, 0xc0),
        (0xe0, 0x92, 0x84),
    ];
    const LIGHT: [(u8, u8, u8); 6] = [
        (0x2f, 0x6f, 0xa3),
        (0x3b, 0x7d, 0x4f),
        (0x9a, 0x6a, 0x12),
        (0x8a, 0x4f, 0x8a),
        (0x2a, 0x7f, 0x7b),
        (0xb0, 0x50, 0x40),
    ];
    let palette = match theme {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
        Theme::Plain => return theme.primary_bold(),
    };
    let hash = label
        .trim_end_matches('?')
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let (r, g, b) = palette[hash as usize % palette.len()];
    Style::default().fg(Color::Rgb(r, g, b))
}

/// Draws the speaker naming popup at the bottom of `text_area` and returns the height left
/// above it.
pub(crate) fn render_speaker_popup(
    text_area: Rect,
    remaining_h: u16,
    state: &mut TuiState,
    buf: &mut Buffer,
) -> u16 {
    let theme = state.theme();
    let width = usize::from(text_area.width);
    let Some(popup) = state.live.speaker_popup.as_ref() else {
        return remaining_h;
    };
    let muted = theme.muted();
    let title = " Name speaker ";
    let mut lines: Vec<StyledSpanLine> = vec![vec![
        ("─".to_string(), theme.rule()),
        (title.to_string(), muted),
        (
            "─".repeat(width.saturating_sub(display_width(title) + 1)),
            theme.rule(),
        ),
    ]];
    let start = popup.selected.saturating_sub(MAX_LISTED - 1);
    for (idx, speaker) in state
        .live
        .speakers
        .iter()
        .enumerate()
        .skip(start)
        .take(MAX_LISTED)
    {
        let (prefix, style) = if idx == popup.selected {
            ("> ", theme.primary_bold())
        } else {
            ("  ", theme.body())
        };
        let label = truncate_to_width(&speaker.label, width.saturating_sub(2));
        lines.push(vec![(prefix.to_string(), style), (label, style)]);
    }
    if let Some(speaker) = state.live.speakers.get(popup.selected) {
        let sample = format!("  \"{}\"", speaker.sample_text);
        lines.push(vec![(truncate_to_width(&sample, width), muted)]);
    }
    let input_row = lines.len() as u16;
    lines.push(Vec::new());
    lines.push(Vec::new());
    let hint = "Up/Down select · Enter save · Esc cancel";
    lines.push(vec![(truncate_to_width(hint, width), muted)]);

    let panel_h = (lines.len() as u16).min(remaining_h);
    if panel_h == 0 {
        return remaining_h;
    }
    let panel_y = text_area
        .y
        .saturating_add(remaining_h.saturating_sub(panel_h));
    render_span_lines(
        Rect::new(text_area.x, panel_y, text_area.width, panel_h),
        &lines[..usize::from(panel_h)],
        buf,
    );
    if input_row < panel_h {
        if let Some(popup) = state.live.speaker_popup.as_mut() {
            state.live.memo_cursor_pos = render_prompted_input_row(
                text_area.x,
                panel_y.saturating_add(input_row),
                width,
                "Name: ",
                &mut popup.input,
                theme,
                buf,
            );
        }
    }
    remaining_h.saturating_sub(panel_h)
}

impl TuiState {
    /// Opens the `p` speaker naming popup on the most recent remote speaker, or shows
    /// [`NO_SPEAKERS_NOTICE`] when none was detected yet (M3).
    pub(crate) fn open_speaker_popup(&mut self) -> bool {
        if self.live.speakers.is_empty() {
            self.notice_text = NO_SPEAKERS_NOTICE.to_string();
            return true;
        }
        if self.notice_text == NO_SPEAKERS_NOTICE {
            self.notice_text.clear();
        }
        self.live.speaker_popup = Some(SpeakerPopupState::select(&self.live.speakers, 0));
        true
    }

    /// Moves the popup selection up or down and re-fills the name input (M3).
    pub(crate) fn move_speaker_selection(&mut self, forward: bool) -> bool {
        let Some(selected) = self.live.speaker_popup.as_ref().map(|p| p.selected) else {
            return false;
        };
        let next = if forward {
            (selected + 1).min(self.live.speakers.len().saturating_sub(1))
        } else {
            selected.saturating_sub(1)
        };
        if next == selected {
            return false;
        }
        self.live.speaker_popup = Some(SpeakerPopupState::select(&self.live.speakers, next));
        true
    }

    /// Closes the popup, sending `RenameSpeaker` for the selected speaker when the trimmed name
    /// is not empty (M3).
    pub(crate) fn submit_speaker_popup(&mut self) -> (bool, TuiAction) {
        let Some(popup) = self.live.speaker_popup.take() else {
            return (false, TuiAction::None);
        };
        self.live.memo_cursor_pos = None;
        let name = popup.input.input.trim();
        let action = match self.live.speakers.get(popup.selected) {
            Some(speaker) if !name.is_empty() => TuiAction::Command(UiCommand::RenameSpeaker {
                cluster_id: speaker.cluster_id,
                name: name.to_string(),
            }),
            _ => TuiAction::None,
        };
        (true, action)
    }

    /// Stores the latest speaker list; an open popup stays on the same speaker, or closes
    /// when that speaker is gone (M3).
    pub(crate) fn apply_speakers(&mut self, speakers: Vec<SpeakerSummary>) {
        let kept = self
            .live
            .speaker_popup
            .as_ref()
            .and_then(|p| self.live.speakers.get(p.selected))
            .and_then(|s| speakers.iter().position(|n| n.cluster_id == s.cluster_id));
        self.live.speakers = speakers;
        match (kept, self.live.speaker_popup.as_mut()) {
            (Some(idx), Some(popup)) => popup.selected = idx,
            (None, Some(_)) => {
                self.live.speaker_popup = None;
                self.live.memo_cursor_pos = None;
            }
            _ => {}
        }
    }
}
