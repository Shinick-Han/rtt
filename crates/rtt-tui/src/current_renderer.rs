//! Pluggable renderer for the newest (current) caption entry (docs/tui-plan.md 3.4).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_uicommon::format::RowStateKind;

use crate::theme::Theme;
use crate::wrap::wrap_text;

/// Input passed to a [`CurrentSentenceRenderer`] for measuring and drawing the current sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentSentenceInput<'a> {
    /// Formatted Korean translation text (may be empty when pending and untranslated).
    pub korean: &'a str,
    /// Original English caption text.
    pub english: &'a str,
    /// Visual state category from `rtt_uicommon::format`.
    pub state: RowStateKind,
    /// Available horizontal width in terminal cells (already excludes left/right side padding).
    pub width: u16,
    /// Active resolved role-based theme palette.
    pub theme: Theme,
}

/// Extension point separating how the newest caption entry is measured and drawn from the rest
/// of the history viewport layout and scrolling logic.
///
/// Alternative renderers (such as double-height terminal text or graphics protocols) can
/// implement this trait without modifying layout or scroll code.
pub trait CurrentSentenceRenderer {
    /// Returns the total number of terminal rows needed to draw `input`.
    fn measure_height(&self, input: CurrentSentenceInput<'_>) -> usize;

    /// Renders the visible slice of `input` into `area` of `buf`, skipping `skip_rows` leading
    /// rows when the entry is partially scrolled off the top edge.
    fn render(
        &self,
        input: CurrentSentenceInput<'_>,
        area: Rect,
        skip_rows: usize,
        buf: &mut Buffer,
    );
}

/// Default current-sentence renderer: `primary + BOLD` translation for both completed and
/// live partial entries (`Done` and `Pending`), `muted` only for `"Translation failed"` (`Failed`), above
/// `muted` English source text (docs/tui-plan.md 3.2 & 3.4).
#[derive(Debug, Default, Clone, Copy)]
pub struct BoldCurrentRenderer;

impl BoldCurrentRenderer {
    fn build_lines(&self, input: CurrentSentenceInput<'_>) -> Vec<(String, Style)> {
        let width = usize::from(input.width);
        if width == 0 {
            return Vec::new();
        }

        let mut out = Vec::new();
        let show_korean = !input.korean.is_empty();
        if show_korean {
            let ko_style = match input.state {
                RowStateKind::Done | RowStateKind::Pending => input.theme.primary_bold(),
                RowStateKind::Failed => input.theme.muted(),
            };
            for line in wrap_text(input.korean, width) {
                out.push((line, ko_style));
            }
        }

        // R4-1: In transcribe mode (Done without translation), promote the source text to the
        // primary bold role that the translation line would have received.
        let en_style = if !show_korean && input.state == RowStateKind::Done {
            input.theme.primary_bold()
        } else {
            input.theme.muted()
        };
        for line in wrap_text(input.english, width) {
            out.push((line, en_style));
        }

        out
    }
}

impl CurrentSentenceRenderer for BoldCurrentRenderer {
    fn measure_height(&self, input: CurrentSentenceInput<'_>) -> usize {
        self.build_lines(input).len()
    }

    fn render(
        &self,
        input: CurrentSentenceInput<'_>,
        area: Rect,
        skip_rows: usize,
        buf: &mut Buffer,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let lines = self.build_lines(input);
        for (offset, (text, style)) in lines
            .into_iter()
            .skip(skip_rows)
            .take(usize::from(area.height))
            .enumerate()
        {
            let y = area.y.saturating_add(offset as u16);
            buf.set_stringn(area.x, y, text, usize::from(area.width), style);
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::{Color, Modifier};

    use super::*;

    #[test]
    fn bold_renderer_bolds_done_and_partial_korean_and_dims_failed_and_english() {
        let renderer = BoldCurrentRenderer;

        let pending_empty = CurrentSentenceInput {
            korean: "",
            english: "Hello world.",
            state: RowStateKind::Pending,
            width: 40,
            theme: Theme::Plain,
        };
        assert_eq!(renderer.measure_height(pending_empty), 1);

        let pending_partial = CurrentSentenceInput {
            korean: "안녕",
            english: "Hello",
            state: RowStateKind::Pending,
            width: 40,
            theme: Theme::Plain,
        };
        assert_eq!(renderer.measure_height(pending_partial), 2);
        let area = Rect::new(0, 0, 40, 2);
        let mut buf_partial = Buffer::empty(area);
        renderer.render(pending_partial, area, 0, &mut buf_partial);
        assert!(buf_partial[(0, 0)].modifier.contains(Modifier::BOLD));
        assert!(!buf_partial[(0, 0)].modifier.contains(Modifier::DIM));
        assert!(buf_partial[(0, 1)].modifier.contains(Modifier::DIM));

        let done = CurrentSentenceInput {
            korean: "안녕 세상.",
            english: "Hello world.",
            state: RowStateKind::Done,
            width: 40,
            theme: Theme::Plain,
        };
        assert_eq!(renderer.measure_height(done), 2);
        let mut buf_done = Buffer::empty(area);
        renderer.render(done, area, 0, &mut buf_done);
        assert!(buf_done[(0, 0)].modifier.contains(Modifier::BOLD));
        assert!(buf_done[(0, 1)].modifier.contains(Modifier::DIM));

        let failed = CurrentSentenceInput {
            korean: "Translation failed",
            english: "Hello world.",
            state: RowStateKind::Failed,
            width: 40,
            theme: Theme::Plain,
        };
        let mut buf_failed = Buffer::empty(area);
        renderer.render(failed, area, 0, &mut buf_failed);
        assert!(buf_failed[(0, 0)].modifier.contains(Modifier::DIM));
        assert!(!buf_failed[(0, 0)].modifier.contains(Modifier::BOLD));
        assert!(buf_failed[(0, 1)].modifier.contains(Modifier::DIM));

        // Dark theme uses RGB roles without DIM.
        let done_dark = CurrentSentenceInput {
            theme: Theme::Dark,
            ..done
        };
        let mut buf_dark = Buffer::empty(area);
        renderer.render(done_dark, area, 0, &mut buf_dark);
        assert_eq!(buf_dark[(0, 0)].fg, Color::Rgb(0xff, 0xff, 0xff));
        assert!(buf_dark[(0, 0)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf_dark[(0, 1)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
        assert!(!buf_dark[(0, 1)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn r4_1_current_done_without_translation_uses_primary_bold_while_pending_and_failed_stay_muted()
    {
        let renderer = BoldCurrentRenderer;
        let area = Rect::new(0, 0, 40, 2);

        // Transcribe mode: Done without translation promotes English source to primary + BOLD.
        let done_no_ko = CurrentSentenceInput {
            korean: "",
            english: "Transcribed final line.",
            state: RowStateKind::Done,
            width: 40,
            theme: Theme::Dark,
        };
        assert_eq!(renderer.measure_height(done_no_ko), 1);
        let mut buf_done = Buffer::empty(area);
        renderer.render(done_no_ko, area, 0, &mut buf_done);
        assert_eq!(buf_done[(0, 0)].fg, Color::Rgb(0xff, 0xff, 0xff));
        assert!(buf_done[(0, 0)].modifier.contains(Modifier::BOLD));

        // Open/Translating without translation stays muted.
        let pending_no_ko = CurrentSentenceInput {
            korean: "",
            english: "Still speaking...",
            state: RowStateKind::Pending,
            width: 40,
            theme: Theme::Dark,
        };
        let mut buf_pending = Buffer::empty(area);
        renderer.render(pending_no_ko, area, 0, &mut buf_pending);
        assert_eq!(buf_pending[(0, 0)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
        assert!(!buf_pending[(0, 0)].modifier.contains(Modifier::BOLD));

        // Failed stays muted for both "Translation failed" and English source.
        let failed = CurrentSentenceInput {
            korean: "Translation failed",
            english: "Failed line.",
            state: RowStateKind::Failed,
            width: 40,
            theme: Theme::Dark,
        };
        let mut buf_failed = Buffer::empty(area);
        renderer.render(failed, area, 0, &mut buf_failed);
        assert_eq!(buf_failed[(0, 0)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
        assert_eq!(buf_failed[(0, 1)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
    }
}
