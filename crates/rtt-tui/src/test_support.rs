//! Shared `TestBackend` rendering and mouse-input helpers for UI integration tests
//! (`liveui-plan` section 5.5).

use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;

use crate::chrome::render_tui;
use crate::current_renderer::BoldCurrentRenderer;
use crate::onboarding::{render_onboarding, OnboardingAction, OnboardingState};
use crate::state::{TuiAction, TuiState};
use crate::wrap::{display_width, middle_truncate_path, truncate_to_width};

/// Default delay between the first and second click in [`double_click`] helpers (well within 400ms).
const DOUBLE_CLICK_STEP: Duration = Duration::from_millis(50);

/// Renders `state` into an offscreen `TestBackend` of size `width x height` and returns the buffer.
///
/// Clears and repopulates `state.hit_map()` as part of [`render_tui`].
#[must_use]
pub fn render_to_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui frame");
    terminal.backend().buffer().clone()
}

/// Renders `state` into an offscreen `TestBackend` of size `width x height` and returns the buffer.
///
/// Clears and repopulates `state.hit_map()` as part of [`render_onboarding`].
#[must_use]
pub fn render_onboarding_to_buffer(state: &mut OnboardingState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create test terminal");
    terminal
        .draw(|frame| render_onboarding(frame, state))
        .expect("draw onboarding frame");
    terminal.backend().buffer().clone()
}

/// Converts a rendered `Buffer` into trimmed newline-separated plain text (wide-glyph aware).
#[must_use]
pub fn buffer_to_text(buf: &Buffer) -> String {
    let mut lines = Vec::with_capacity(usize::from(buf.area.height));
    for y in 0..buf.area.height {
        let mut row = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            row.push_str(sym);
            x = x.saturating_add(w);
        }
        lines.push(row.trim_end().to_string());
    }
    lines.join("\n")
}

/// Finds the first cell column `x` where `needle` appears on row `y` of `buf`.
#[must_use]
pub fn find_text_in_row(buf: &Buffer, y: u16, needle: &str) -> Option<u16> {
    if y >= buf.area.height || needle.is_empty() {
        return None;
    }
    let mut line = String::new();
    let mut cell_xs = Vec::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        for _ in sym.chars() {
            cell_xs.push(x);
        }
        line.push_str(sym);
        x = x.saturating_add(w);
    }
    let byte_pos = line.find(needle)?;
    let char_idx = line[..byte_pos].chars().count();
    cell_xs.get(char_idx).copied()
}

/// Finds the first `(x, y)` cell coordinate where `needle` appears anywhere in `buf`.
#[must_use]
pub fn find_text(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buf.area.height {
        if let Some(x) = find_text_in_row(buf, y, needle) {
            return Some((x, y));
        }
    }
    None
}

/// Finds every `(x, y)` cell coordinate where `needle` appears across all rows of `buf`.
#[must_use]
pub fn find_text_all(buf: &Buffer, needle: &str) -> Vec<(u16, u16)> {
    let mut matches = Vec::new();
    if needle.is_empty() {
        return matches;
    }
    for y in 0..buf.area.height {
        let mut line = String::new();
        let mut cell_xs = Vec::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            for _ in sym.chars() {
                cell_xs.push(x);
            }
            line.push_str(sym);
            x = x.saturating_add(w);
        }
        let mut search_from = 0usize;
        while let Some(rel) = line[search_from..].find(needle) {
            let byte_pos = search_from + rel;
            let char_idx = line[..byte_pos].chars().count();
            if let Some(&cell_x) = cell_xs.get(char_idx) {
                matches.push((cell_x, y));
            }
            search_from = byte_pos + needle.len();
        }
    }
    matches
}

/// Builds a plain left-button press [`MouseEvent`] at `(x, y)` with no modifiers.
#[must_use]
pub const fn left_click_event(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

/// Builds a vertical scroll wheel [`MouseEvent`] at `(x, y)` with no modifiers.
#[must_use]
pub const fn wheel_event(x: u16, y: u16, down: bool) -> MouseEvent {
    MouseEvent {
        kind: if down {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        },
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

/// Sends a single left-click at `(x, y)` to `state`.
pub fn click(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction) {
    state.handle_mouse(left_click_event(x, y), now)
}

/// Sends a double-click (two left-clicks 50ms apart) at `(x, y)` to `state`.
///
/// Returns `(changed_any, second_click_action)`.
pub fn double_click(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction) {
    let (c1, _) = state.handle_mouse(left_click_event(x, y), now);
    let (c2, act2) = state.handle_mouse(left_click_event(x, y), now + DOUBLE_CLICK_STEP);
    (c1 || c2, act2)
}

/// Sends a mouse wheel scroll event at `(x, y)` to `state`.
pub fn wheel(state: &mut TuiState, x: u16, y: u16, down: bool, now: Instant) -> (bool, TuiAction) {
    state.handle_mouse(wheel_event(x, y, down), now)
}

/// Sends a single left-click at `(x, y)` to an [`OnboardingState`].
pub fn click_onboarding(
    state: &mut OnboardingState,
    x: u16,
    y: u16,
    now: Instant,
) -> (bool, OnboardingAction) {
    state.handle_mouse(left_click_event(x, y), now)
}

/// Sends a double-click (two left-clicks 50ms apart) at `(x, y)` to an [`OnboardingState`].
///
/// Returns `(changed_any, second_click_action)`.
pub fn double_click_onboarding(
    state: &mut OnboardingState,
    x: u16,
    y: u16,
    now: Instant,
) -> (bool, OnboardingAction) {
    let (c1, _) = state.handle_mouse(left_click_event(x, y), now);
    let (c2, act2) = state.handle_mouse(left_click_event(x, y), now + DOUBLE_CLICK_STEP);
    (c1 || c2, act2)
}

/// Sends a mouse wheel scroll event at `(x, y)` to an [`OnboardingState`].
pub fn wheel_onboarding(
    state: &mut OnboardingState,
    x: u16,
    y: u16,
    down: bool,
    now: Instant,
) -> (bool, OnboardingAction) {
    state.handle_mouse(wheel_event(x, y, down), now)
}

/// Replaces `rtt <APP_VERSION>` with `rtt <version>` in rendered screen captures while preserving
/// right-border box alignment so captures stay valid across workspace version bumps (C-3).
#[must_use]
pub fn normalize_capture_version(text: &str) -> String {
    normalize_capture_version_for(text, rtt_runtime::APP_VERSION)
}

/// Replaces `rtt <version>` (for a given version string) with `rtt <version>` while preserving
/// right-border box alignment.
#[must_use]
pub fn normalize_capture_version_for(text: &str, version: &str) -> String {
    let needle = format!("rtt {version}");
    const PLACEHOLDER: &str = "rtt <version>";
    if !text.contains(&needle) {
        return text.to_string();
    }
    let needle_w = display_width(&needle);
    let placeholder_w = display_width(PLACEHOLDER);
    text.split('\n')
        .map(|line| {
            if !line.contains(&needle) {
                return line.to_string();
            }
            let replaced = line.replace(&needle, PLACEHOLDER);
            let count = line.matches(&needle).count();
            if let Some(pos) = replaced.find(PLACEHOLDER) {
                let after_placeholder = pos + PLACEHOLDER.len();
                if let Some(rel_border) = replaced[after_placeholder..].find(['│', '╭', '╰'])
                {
                    let border_idx = after_placeholder + rel_border;
                    let before_border = &replaced[..border_idx];
                    let from_border = &replaced[border_idx..];
                    if placeholder_w > needle_w {
                        let shrink = (placeholder_w - needle_w) * count;
                        let orig_before_w = display_width(before_border).saturating_sub(shrink);
                        let trailing_spaces = before_border
                            .bytes()
                            .rev()
                            .take_while(|&b| b == b' ')
                            .count();
                        let min_margin = usize::from(trailing_spaces > 0);
                        if trailing_spaces >= shrink + min_margin {
                            let kept = &before_border[..before_border.len() - shrink];
                            return format!("{kept}{from_border}");
                        }
                        if min_margin > 0 {
                            if let Some(after_sep) =
                                before_border[after_placeholder..].strip_prefix(" · ")
                            {
                                let prefix_end = after_placeholder + " · ".len();
                                let prefix = &before_border[..prefix_end];
                                let prefix_w = display_width(prefix);
                                let path_budget = orig_before_w
                                    .saturating_sub(prefix_w)
                                    .saturating_sub(min_margin);
                                let clipped =
                                    middle_truncate_path(after_sep.trim_end(), path_budget);
                                let used_w = prefix_w + display_width(&clipped);
                                let pad = orig_before_w.saturating_sub(used_w);
                                return format!(
                                    "{prefix}{clipped}{}{from_border}",
                                    " ".repeat(pad)
                                );
                            }
                        }
                        let kept = truncate_to_width(before_border, orig_before_w);
                        let pad = orig_before_w.saturating_sub(display_width(&kept));
                        return format!("{kept}{}{from_border}", " ".repeat(pad));
                    }
                    if needle_w > placeholder_w {
                        let grow = (needle_w - placeholder_w) * count;
                        return format!("{before_border}{}{from_border}", " ".repeat(grow));
                    }
                }
            }
            replaced
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_capture_version_preserves_box_width_across_version_lengths() {
        let line_short =
            r"│ rtt 0.7.0 · C:\Users\demo\Tools\rtt\rtt.exe                                  │";
        let line_longer =
            r"│ rtt 0.10.0 · C:\Users\demo\Tools\rtt\rtt.exe                                 │";
        let expected =
            r"│ rtt <version> · C:\Users\demo\Tools\rtt\rtt.exe                              │";
        assert_eq!(display_width(line_short), 80);
        assert_eq!(display_width(line_longer), 80);
        assert_eq!(display_width(expected), 80);
        assert_eq!(normalize_capture_version_for(line_short, "0.7.0"), expected);
        assert_eq!(
            normalize_capture_version_for(line_longer, "0.10.0"),
            expected
        );

        let narrow_52 = r"│ rtt 0.7.0 · C:\Users\demo\Tools\rtt\rtt.exe      │";
        let expected_52 = r"│ rtt <version> · C:\Users\demo\Tools\rtt\rtt.exe  │";
        assert_eq!(display_width(narrow_52), 52);
        assert_eq!(display_width(expected_52), 52);
        assert_eq!(
            normalize_capture_version_for(narrow_52, "0.7.0"),
            expected_52
        );

        let popup_52 = r"│ │ rtt 0.10.0 · C:\Users\demo\Tools\rtt\rtt.exe │ │";
        assert_eq!(display_width(popup_52), 52);
        let norm_popup_52 = normalize_capture_version_for(popup_52, "0.10.0");
        assert_eq!(display_width(&norm_popup_52), 52);
        assert!(norm_popup_52.contains("rtt <version> · "));
        assert!(norm_popup_52.ends_with(" │ │"));
    }
}
