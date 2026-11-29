//! Unicode display-width text wrapping, truncation, and dialogue alignment helpers
//! (docs/tui-plan.md 3.3, docs/mic-plan.md MU-4 / M4a).

use ratatui::buffer::Buffer;
use ratatui::style::Style;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Content width below which dialogue items use 100% of available width instead of 80% (MU-4).
pub const DIALOGUE_NARROW_THRESHOLD: usize = 40;

/// Minimum dialogue item width (cells) when `content_width >= DIALOGUE_NARROW_THRESHOLD` (MU-4).
pub const DIALOGUE_MIN_ITEM_WIDTH: usize = 30;

/// A single wrapped line positioned horizontally within a content region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignedLine {
    /// Wrapped text fitting within the target item width.
    pub text: String,
    /// Horizontal cell offset from the left edge of the content region.
    pub x_offset: usize,
    /// Terminal cell display width of `text`.
    pub width: usize,
}

/// Computes the maximum wrapping width for a single dialogue entry given `content_width` (MU-4):
/// - If `content_width < 40`, uses 100% (`content_width`).
/// - Otherwise uses `floor(content_width * 0.8)`, clamped to `[30, content_width]`.
#[must_use]
pub const fn dialogue_item_width(content_width: usize) -> usize {
    if content_width < DIALOGUE_NARROW_THRESHOLD {
        content_width
    } else {
        let eighty_pct = content_width.saturating_mul(80) / 100;
        let clamped_min = if eighty_pct < DIALOGUE_MIN_ITEM_WIDTH {
            DIALOGUE_MIN_ITEM_WIDTH
        } else {
            eighty_pct
        };
        if clamped_min > content_width {
            content_width
        } else {
            clamped_min
        }
    }
}

/// Computes the left-edge horizontal cell offset so a line of `line_width` cells ends flush
/// against the right edge of `content_width`.
#[must_use]
pub const fn right_align_offset(line_width: usize, content_width: usize) -> usize {
    content_width.saturating_sub(line_width)
}

/// Wraps `text` to [`dialogue_item_width(content_width)`] and positions every resulting line
/// flush against the right edge of `content_width` (2-cell Hangul width aware, MU-4 / M4a).
#[must_use]
pub fn wrap_right_aligned(text: &str, content_width: usize) -> Vec<AlignedLine> {
    if content_width == 0 || text.is_empty() {
        return Vec::new();
    }
    let item_width = dialogue_item_width(content_width);
    wrap_text(text, item_width)
        .into_iter()
        .map(|line| {
            let width = display_width(&line);
            let x_offset = right_align_offset(width, content_width);
            AlignedLine {
                text: line,
                x_offset,
                width,
            }
        })
        .collect()
}

/// Returns the terminal cell display width of `text`.
#[must_use]
pub fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Truncates `text` so its display width is at most `max_width` terminal cells.
#[must_use]
pub fn truncate_to_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let cw = ch.width().unwrap_or(0);
        if width.saturating_add(cw) > max_width {
            break;
        }
        out.push(ch);
        width = width.saturating_add(cw);
    }
    out
}

/// Truncates a long path or single-line string in the middle (`prefix…suffix`) so its display
/// width is at most `max_width` terminal cells, preserving both the drive/root prefix and the
/// trailing folder/file name (docs/session-plan.md U-7, U-9).
#[must_use]
pub fn middle_truncate_path(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width <= 3 {
        return truncate_to_width(text, max_width);
    }

    let budget = max_width.saturating_sub(1); // reserve 1 cell for '…'
    let head_budget = budget / 2;
    let tail_budget = budget.saturating_sub(head_budget);

    let mut head = String::new();
    let mut head_w = 0usize;
    for ch in text.chars() {
        let cw = ch.width().unwrap_or(0);
        if head_w.saturating_add(cw) > head_budget {
            break;
        }
        head.push(ch);
        head_w = head_w.saturating_add(cw);
    }

    let mut tail_chars: Vec<char> = Vec::new();
    let mut tail_w = 0usize;
    for ch in text.chars().rev() {
        let cw = ch.width().unwrap_or(0);
        if tail_w.saturating_add(cw) > tail_budget {
            break;
        }
        tail_chars.push(ch);
        tail_w = tail_w.saturating_add(cw);
    }
    tail_chars.reverse();

    let mut out = String::with_capacity(head.len() + 3 + tail_chars.len() * 3);
    out.push_str(&head);
    out.push('…');
    for ch in tail_chars {
        out.push(ch);
    }
    out
}

/// Wraps `text` into lines whose display width fits within `max_width` terminal cells.
///
/// Rules:
/// - Handles double-width CJK/Korean characters and mixed ASCII text accurately via `unicode-width`.
/// - Prefers breaking at spaces between words; breaks long unbroken tokens at cell boundaries.
/// - Never drops any non-whitespace character.
/// - For extreme `max_width == 1` with a double-width character (width 2), places that single
///   character alone on a line so no character is lost and wrapping always makes progress.
#[must_use]
pub fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 || text.is_empty() {
        return Vec::new();
    }

    let mut lines = Vec::new();

    for paragraph in text.split('\n') {
        let para = paragraph.trim_end_matches('\r');
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }

        let mut cur = String::new();
        let mut cur_w = 0usize;

        for word in para.split(' ') {
            if word.is_empty() {
                continue;
            }
            let word_w = display_width(word);

            if !cur.is_empty() {
                if cur_w.saturating_add(1).saturating_add(word_w) <= max_width {
                    cur.push(' ');
                    cur.push_str(word);
                    cur_w = cur_w.saturating_add(1).saturating_add(word_w);
                    continue;
                }
                lines.push(std::mem::take(&mut cur));
                cur_w = 0;
            }

            if word_w <= max_width {
                cur.push_str(word);
                cur_w = word_w;
            } else {
                // Break long unbroken token across lines without losing any character.
                for ch in word.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if !cur.is_empty() && cur_w.saturating_add(cw) > max_width {
                        lines.push(std::mem::take(&mut cur));
                        cur_w = 0;
                    }
                    cur.push(ch);
                    cur_w = cur_w.saturating_add(cw);
                }
            }
        }

        if !cur.is_empty() {
            lines.push(cur);
        }
    }

    lines
}

/// Renders styled `(text, style)` spans on a single row, clipping to `max_width` terminal cells.
pub(crate) fn render_span_line_clipped(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style)],
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    for (text, style) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            buf.set_stringn(x.saturating_add(cursor as u16), y, &clipped, w, *style);
            cursor = cursor.saturating_add(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn non_ws(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn assert_wrap_invariants(input: &str, max_width: usize) -> Vec<String> {
        let wrapped = wrap_text(input, max_width);
        let rejoined: String = wrapped.iter().flat_map(|l| l.chars()).collect();
        assert_eq!(
            non_ws(&rejoined),
            non_ws(input),
            "characters lost for width={max_width}, input={input:?}, wrapped={wrapped:?}"
        );
        for line in &wrapped {
            let w = display_width(line);
            if max_width >= 2 {
                assert!(
                    w <= max_width,
                    "line {line:?} width {w} exceeded max_width {max_width}"
                );
            } else if max_width == 1 {
                // Single double-width character cannot physically be <= 1 without dropping it.
                assert!(
                    w <= 1 || line.chars().count() == 1,
                    "line {line:?} width {w} exceeded max_width 1 with multiple chars"
                );
            }
        }
        wrapped
    }

    #[test]
    fn wrap_korean_only_fits_width_without_loss() {
        let text = "오늘 날씨가 정말 좋아서 공원에서 천천히 산책하고 싶어요.";
        for w in [4, 10, 20, 40] {
            let lines = assert_wrap_invariants(text, w);
            assert!(!lines.is_empty());
        }
    }

    #[test]
    fn wrap_english_only_preserves_words_and_width() {
        let text = "The quick brown fox jumps over the lazy dog near the quiet river.";
        for w in [10, 20, 40, 80] {
            let lines = assert_wrap_invariants(text, w);
            assert!(!lines.is_empty());
        }
        let lines = assert_wrap_invariants("Hello world", 8);
        assert_eq!(lines, vec!["Hello", "world"]);
    }

    #[test]
    fn wrap_mixed_korean_and_english_text() {
        let text = "Rust의 ratatui와 unicode-width를 써서 한글과 English가 섞인 문장을 접습니다.";
        for w in [6, 12, 24, 40, 80] {
            let lines = assert_wrap_invariants(text, w);
            assert!(!lines.is_empty());
        }
    }

    #[test]
    fn wrap_long_unbroken_token_splits_at_width() {
        let ascii_long = "abcdefghijklmnopqrstuvwxyz0123456789";
        let lines = assert_wrap_invariants(ascii_long, 10);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "abcdefghij");

        let korean_long = "가나다라마바사아자차카타파하";
        let ko_lines = assert_wrap_invariants(korean_long, 5);
        // Each Hangul char is 2 cells -> max 2 chars (4 cells) per 5-cell line.
        assert_eq!(
            ko_lines,
            vec!["가나", "다라", "마바", "사아", "자차", "카타", "파하"]
        );
    }

    #[test]
    fn wrap_extreme_narrow_widths_one_to_three() {
        let samples = ["abcdef", "한글테스트", "a한b글c", "hello world 안녕"];
        for sample in samples {
            for w in 1..=3 {
                let lines = assert_wrap_invariants(sample, w);
                assert!(!lines.is_empty());
            }
        }
        assert!(wrap_text("anything", 0).is_empty());
        assert!(wrap_text("", 10).is_empty());
    }

    #[test]
    fn truncate_to_width_respects_cjk_cell_boundaries() {
        assert_eq!(truncate_to_width("오늘 $0.05", 5), "오늘 ");
        assert_eq!(truncate_to_width("오늘 $0.05", 3), "오");
        assert_eq!(truncate_to_width("abc", 0), "");
    }

    #[test]
    fn middle_truncate_path_preserves_prefix_and_tail_within_width() {
        let path = "C:\\Users\\korean_user\\Documents\\RTT\\회의녹음폴더";
        assert_eq!(middle_truncate_path(path, 100), path);

        let short = middle_truncate_path(path, 22);
        assert!(display_width(&short) <= 22, "got {short:?}");
        assert!(short.contains('…'), "expected ellipsis in {short:?}");
        assert!(
            short.starts_with("C:\\"),
            "expected root prefix in {short:?}"
        );
        assert!(short.ends_with("폴더"), "expected tail in {short:?}");

        assert_eq!(middle_truncate_path(path, 0), "");
        assert!(display_width(&middle_truncate_path(path, 3)) <= 3);
    }

    #[test]
    fn m4a_dialogue_item_width_follows_80_pct_min_30_and_100_pct_below_40() {
        assert_eq!(dialogue_item_width(0), 0);
        assert_eq!(dialogue_item_width(1), 1);
        assert_eq!(dialogue_item_width(20), 20);
        assert_eq!(dialogue_item_width(30), 30);
        assert_eq!(dialogue_item_width(39), 39);
        assert_eq!(dialogue_item_width(40), 32);
        assert_eq!(dialogue_item_width(41), 32);
        assert_eq!(dialogue_item_width(60), 48);
        assert_eq!(dialogue_item_width(80), 64);
        assert_eq!(dialogue_item_width(120), 96);
    }

    #[test]
    fn m4a_wrap_right_aligned_korean_english_mixed_touches_exact_right_edge() {
        let samples = [
            "Maybe you just need a better build.",
            "한글 문장이 오른쪽 끝에 정확히 붙어서 줄바꿈되는지 확인합니다.",
            "Honestly I liked it, 근데 last boss가 너무 쉬웠어! 12345",
            "가나다라마바사아자차카타파하ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        ];

        for content_w in [20usize, 36, 39, 40, 80, 120] {
            let max_item_w = dialogue_item_width(content_w);
            for sample in samples {
                let lines = wrap_right_aligned(sample, content_w);
                assert!(!lines.is_empty(), "empty lines for width={content_w}");

                let rejoined: String = lines.iter().map(|l| l.text.as_str()).collect();
                assert_eq!(
                    non_ws(&rejoined),
                    non_ws(sample),
                    "dropped characters for width={content_w}, sample={sample:?}"
                );

                for line in &lines {
                    let measured = display_width(&line.text);
                    assert_eq!(line.width, measured);
                    assert!(
                        measured <= max_item_w,
                        "line {:?} width {measured} exceeded item_width {max_item_w} (content_w={content_w})",
                        line.text
                    );
                    assert_eq!(
                        line.x_offset + measured,
                        content_w,
                        "line {:?} must end flush at content_w={content_w} (x_offset={}, width={measured})",
                        line.text,
                        line.x_offset
                    );
                }
            }
        }

        assert!(wrap_right_aligned("hello", 0).is_empty());
        assert!(wrap_right_aligned("", 80).is_empty());
    }
}
