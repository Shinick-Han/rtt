//! Ratatui layout and rendering for RTT TUI (docs/tui-plan.md 3.1–3.4).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Frame;
use rtt_uicommon::format::{FormattedRow, RowStateKind};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::current_renderer::{CurrentSentenceInput, CurrentSentenceRenderer};
use crate::state::{AlertLine, TuiState, COPIED_LABEL};
use crate::wrap::{display_width, truncate_to_width, wrap_text};

const MAX_RAW_ALERT_LINES: usize = 3;

/// Single-cell thumb glyph used for the vertical history scrollbar (R2-2).
pub const SCROLLBAR_THUMB_SYMBOL: &str = "│";

/// Renders the full RTT terminal screen into `frame`:
/// 1. History area (remaining height; past rows + pluggable current sentence renderer)
/// 2. Reply area (only when structured replies are open; preceded by a single horizontal rule)
/// 3. Alert/info line (only when present; plain text, ANSI red only for errors)
/// 4. Footer line (cost on left, key hint on right; shrinks hint first when narrow)
pub fn render_tui<R: CurrentSentenceRenderer>(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    current_renderer: &R,
) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let buf = frame.buffer_mut();
    let width = usize::from(area.width);

    // 4. Footer occupies the bottom row (always 1 row when height >= 1).
    let footer_h: u16 = 1;
    let footer_y = area.y.saturating_add(area.height.saturating_sub(footer_h));
    let cost_text = state.cost_text();
    let reply_open = state.is_reply_open();
    let reply_generating = state.is_reply_generating();
    render_footer(
        Rect::new(area.x, footer_y, area.width, footer_h),
        &cost_text,
        reply_open,
        reply_generating,
        state.throbber_state_mut(),
        buf,
    );

    let mut remaining_h = area.height.saturating_sub(footer_h);
    if remaining_h == 0 {
        return;
    }

    // 3. Alert/info lines (only when present).
    let alert_lines = build_alert_lines(state.active_alert().as_ref(), width);
    let alert_h = (alert_lines.len() as u16).min(remaining_h);
    if alert_h > 0 {
        let alert_y = area.y.saturating_add(remaining_h.saturating_sub(alert_h));
        render_styled_lines(
            Rect::new(area.x, alert_y, area.width, alert_h),
            &alert_lines[..usize::from(alert_h)],
            buf,
        );
        remaining_h = remaining_h.saturating_sub(alert_h);
    }

    if remaining_h == 0 {
        return;
    }

    // 2. Reply area (only when structured replies are open).
    if state.is_reply_open() {
        let reply_lines = build_reply_lines(state.reply_options(), state.copied_index(), width);
        let max_reply_h = remaining_h;
        let reply_h = (reply_lines.len() as u16).min(max_reply_h);
        if reply_h > 0 {
            let reply_y = area.y.saturating_add(remaining_h.saturating_sub(reply_h));
            render_styled_lines(
                Rect::new(area.x, reply_y, area.width, reply_h),
                &reply_lines[..usize::from(reply_h)],
                buf,
            );
            remaining_h = remaining_h.saturating_sub(reply_h);
        }
    }

    // 1. History area fills all remaining height.
    if remaining_h > 0 {
        let history_area = Rect::new(area.x, area.y, area.width, remaining_h);
        render_history(history_area, state, current_renderer, buf);
    }
}

fn render_styled_lines(area: Rect, lines: &[(String, Style)], buf: &mut Buffer) {
    for (idx, (text, style)) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y.saturating_add(idx as u16);
        buf.set_stringn(area.x, y, text, usize::from(area.width), *style);
    }
}

fn build_alert_lines(alert: Option<&AlertLine>, width: usize) -> Vec<(String, Style)> {
    let Some(alert) = alert else {
        return Vec::new();
    };
    if width == 0 {
        return Vec::new();
    }

    let style = if alert.is_error {
        Style::default().fg(Color::Red)
    } else {
        Style::default().add_modifier(Modifier::DIM)
    };

    if alert.is_raw {
        wrap_text(&alert.text, width)
            .into_iter()
            .take(MAX_RAW_ALERT_LINES)
            .map(|line| (line, style))
            .collect()
    } else {
        vec![(truncate_to_width(&alert.text, width), style)]
    }
}

fn build_reply_lines(
    replies: &[(String, String)],
    copied_index: Option<usize>,
    width: usize,
) -> Vec<(String, Style)> {
    if width == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let dim = Style::default().add_modifier(Modifier::DIM);
    let normal = Style::default();

    // Single horizontal divider directly above the reply area (3.1 & 3.2).
    out.push(("─".repeat(width), dim));

    let content_width = width.saturating_sub(2).max(1);
    for (idx, (en, ko)) in replies.iter().enumerate() {
        let is_copied = copied_index == Some(idx);
        let en_text = if is_copied {
            format!("{en} {COPIED_LABEL}")
        } else {
            en.clone()
        };
        let en_wrapped = wrap_text(&en_text, content_width);
        let prefix = format!("{} ", idx + 1);
        for (line_idx, line) in en_wrapped.into_iter().enumerate() {
            let formatted = if line_idx == 0 {
                format!("{prefix}{line}")
            } else {
                format!("  {line}")
            };
            out.push((truncate_to_width(&formatted, width), normal));
        }

        let ko_wrapped = wrap_text(ko, content_width);
        for line in ko_wrapped {
            let formatted = format!("  {line}");
            out.push((truncate_to_width(&formatted, width), dim));
        }
    }

    out
}

fn render_footer(
    area: Rect,
    cost_text: &str,
    reply_open: bool,
    reply_generating: bool,
    throbber_state: &mut ThrobberState,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let dim = Style::default().add_modifier(Modifier::DIM);
    let cost = truncate_to_width(cost_text, width);
    let cost_w = display_width(&cost);
    buf.set_stringn(area.x, area.y, &cost, width, dim);

    // Require at least 1 cell gap after the cost string; shrink or drop hint before touching cost.
    let available_for_hint = width.saturating_sub(cost_w.saturating_add(1));
    if available_for_hint == 0 {
        return;
    }

    if reply_generating {
        // Spinner (1 cell) + 1 space + label ("추천 중 · q 종료" or narrow "추천 중") in DIM.
        let labels: &[&str] = &["추천 중 · q 종료", "추천 중"];
        let spinner_prefix_w = 2usize; // 1-cell braille glyph + 1 separating space
        if let Some(label) = labels
            .iter()
            .copied()
            .find(|l| spinner_prefix_w.saturating_add(display_width(l)) <= available_for_hint)
        {
            let total_w = spinner_prefix_w.saturating_add(display_width(label));
            let hint_x = area.x.saturating_add(width.saturating_sub(total_w) as u16);
            let throbber = Throbber::default()
                .label(Span::styled(label, dim))
                .style(dim)
                .throbber_style(dim)
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            StatefulWidget::render(
                throbber,
                Rect::new(hint_x, area.y, total_w as u16, 1),
                buf,
                throbber_state,
            );
        } else {
            // Very narrow fallback: render truncated "<spinner> 추천 중" without touching cost.
            let throbber = Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            let sym = throbber.to_symbol_span(throbber_state);
            let combined = format!("{}추천 중", sym.content);
            let truncated = truncate_to_width(&combined, available_for_hint);
            let trunc_w = display_width(&truncated);
            if trunc_w > 0 && cost_w.saturating_add(1).saturating_add(trunc_w) <= width {
                let hint_x = area.x.saturating_add(width.saturating_sub(trunc_w) as u16);
                buf.set_stringn(hint_x, area.y, &truncated, trunc_w, dim);
            }
        }
        return;
    }

    let candidates: &[&str] = if reply_open {
        &[
            "1-3 복사 · Enter 다시 · Esc 닫기",
            "1-3 복사 · Enter · Esc",
            "1-3 · Esc",
        ]
    } else {
        &["Enter 답변 · q 종료", "Enter · q"]
    };

    let chosen_hint = candidates
        .iter()
        .copied()
        .find(|h| display_width(h) <= available_for_hint)
        .map(str::to_string)
        .unwrap_or_else(|| truncate_to_width(candidates[candidates.len() - 1], available_for_hint));

    let hint_w = display_width(&chosen_hint);
    if hint_w > 0 && cost_w.saturating_add(1).saturating_add(hint_w) <= width {
        let hint_x = area.x.saturating_add(width.saturating_sub(hint_w) as u16);
        buf.set_stringn(hint_x, area.y, &chosen_hint, hint_w, dim);
    }
}

fn build_past_entry_lines(row: &FormattedRow, width: usize) -> Vec<(String, Style)> {
    let mut lines = Vec::new();
    let dim = Style::default().add_modifier(Modifier::DIM);
    let normal = Style::default();

    if !row.translation.is_empty() {
        let ko_style = match row.state_kind {
            RowStateKind::Done => normal,
            RowStateKind::Pending | RowStateKind::Failed => dim,
        };
        for line in wrap_text(&row.translation, width) {
            lines.push((line, ko_style));
        }
    }

    for line in wrap_text(&row.source, width) {
        lines.push((line, dim));
    }

    lines
}

fn render_history<R: CurrentSentenceRenderer>(
    area: Rect,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    // Always reserve the rightmost 1 column for the optional vertical scrollbar so text never
    // reflows when scrolling up/down (R2-2).
    let text_w = area.width.saturating_sub(1);
    let width = usize::from(text_w);
    let viewport_h = usize::from(area.height);
    if width == 0 || viewport_h == 0 {
        state.sync_scroll_metrics(0, viewport_h);
        return;
    }

    let row_count = state.rows().len();
    if row_count == 0 {
        state.sync_scroll_metrics(0, viewport_h);
        return;
    }

    // Build all past entries (0..row_count - 1) plus blank separator lines between items.
    let mut past_lines: Vec<(String, Style)> = Vec::new();
    for row in &state.rows()[..row_count - 1] {
        let entry_lines = build_past_entry_lines(row, width);
        past_lines.extend(entry_lines);
        // One blank line separating this item from the next item (3.1).
        past_lines.push((String::new(), Style::default()));
    }

    // Measure the newest (current) entry through the pluggable renderer (3.4) with reserved width.
    let current_h = {
        let last_row = &state.rows()[row_count - 1];
        current_renderer.measure_height(CurrentSentenceInput {
            korean: &last_row.translation,
            english: &last_row.source,
            state: last_row.state_kind,
            width: text_w,
        })
    };

    let past_h = past_lines.len();
    let total_lines = past_h.saturating_add(current_h);
    let scroll_top = state.sync_scroll_metrics(total_lines, viewport_h);

    // Anchor to bottom when total content is shorter than the viewport so the newest entry
    // sits directly above the bottom dock (matching rtt-ui).
    let y_base = if total_lines < viewport_h {
        area.y
            .saturating_add(viewport_h.saturating_sub(total_lines) as u16)
    } else {
        area.y
    };

    let visible_end = scroll_top.saturating_add(viewport_h).min(total_lines);

    // Draw visible slice of past_lines ([0..past_h)).
    if scroll_top < past_h {
        let past_end = visible_end.min(past_h);
        for (offset, (text, style)) in past_lines[scroll_top..past_end].iter().enumerate() {
            if !text.is_empty() {
                let y = y_base.saturating_add(offset as u16);
                buf.set_stringn(area.x, y, text, width, *style);
            }
        }
    }

    // Draw visible slice of current entry ([past_h..past_h + current_h)).
    if visible_end > past_h && current_h > 0 {
        let last_row = &state.rows()[row_count - 1];
        let current_input = CurrentSentenceInput {
            korean: &last_row.translation,
            english: &last_row.source,
            state: last_row.state_kind,
            width: text_w,
        };
        let cur_start = scroll_top.max(past_h);
        let skip_rows = cur_start.saturating_sub(past_h);
        let visible_rows = visible_end.saturating_sub(cur_start);
        let y_offset = cur_start.saturating_sub(scroll_top);
        let slice_rect = Rect::new(
            area.x,
            y_base.saturating_add(y_offset as u16),
            text_w,
            visible_rows as u16,
        );
        current_renderer.render(current_input, slice_rect, skip_rows, buf);
    }

    // Draw thumb-only DIM scrollbar in the reserved rightmost column only when scrolled up
    // (follow == false) and content overflows the viewport (R2-2).
    if !state.is_following() && total_lines > viewport_h {
        let max_scroll = total_lines.saturating_sub(viewport_h);
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(viewport_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(Style::default().add_modifier(Modifier::DIM));
        let sb_area = Rect::new(area.x.saturating_add(text_w), area.y, 1, area.height);
        StatefulWidget::render(scrollbar, sb_area, buf, &mut sb_state);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use rtt_core::{
        EntryState, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId,
        SourceStatus, StatsSnapshot, Timestamp, UiUpdate, Usage,
    };
    use time::UtcOffset;

    use crate::current_renderer::BoldCurrentRenderer;

    use super::*;

    fn render_to_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        let renderer = BoldCurrentRenderer;
        terminal
            .draw(|frame| render_tui(frame, state, &renderer))
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    fn buffer_to_text(buf: &Buffer) -> String {
        let mut lines = Vec::new();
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

    fn mk_entry(id: u64, src: &str, ko: Option<&str>, state: EntryState) -> LogEntry {
        LogEntry {
            id: SentenceId(id),
            at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
            source: src.to_string(),
            translation: ko.map(str::to_string),
            state,
        }
    }

    fn sample_replies() -> ReplyOutput {
        ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_en: "How are you?".to_string(),
                target_ko: "어떻게 지내?".to_string(),
                replies: vec![
                    ReplyPair {
                        en: "Doing great, thanks!".to_string(),
                        ko: "잘 지내, 고마워!".to_string(),
                    },
                    ReplyPair {
                        en: "Pretty busy this week.".to_string(),
                        ko: "이번 주는 좀 바빠.".to_string(),
                    },
                    ReplyPair {
                        en: "Not bad at all.".to_string(),
                        ko: "전혀 나쁘지 않아.".to_string(),
                    },
                ],
            }),
            usage: Usage::default(),
        }
    }

    fn assert_no_background_colors_and_only_allowed_fg(buf: &Buffer) {
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let cell = &buf[(x, y)];
                assert_eq!(cell.bg, Color::Reset, "unexpected bg at ({x},{y})");
                assert!(
                    matches!(cell.fg, Color::Reset | Color::Red),
                    "unexpected fg {:?} at ({x},{y})",
                    cell.fg
                );
            }
        }
    }

    #[test]
    fn renders_empty_state_with_cost_and_hints() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let buf = render_to_buffer(&mut st, 80, 10);
        assert_no_background_colors_and_only_allowed_fg(&buf);
        let text = buffer_to_text(&buf);
        assert!(text.contains("오늘 $0.00"));
        assert!(text.contains("Enter 답변 · q 종료"));
    }

    #[test]
    fn renders_all_four_entry_states_and_current_bold_emphasis() {
        let mut st = TuiState::new(UtcOffset::UTC);
        // 1. Open (no Korean line)
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence without translation",
            None,
            EntryState::Open,
        )));
        let buf_open = render_to_buffer(&mut st, 80, 10);
        let text_open = buffer_to_text(&buf_open);
        assert!(text_open.contains("Open sentence without translation"));
        assert!(!text_open.contains("번역 실패"));

        // 2. Translating + partial translation as current entry -> BOLD Korean, DIM English (R1-3)
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence translating",
            Some("번역 중인 문장"),
            EntryState::Translating,
        )));
        let buf_part = render_to_buffer(&mut st, 80, 10);
        let text_part = buffer_to_text(&buf_part);
        assert!(text_part.contains("번역 중인 문장"));
        // Korean line is at row 7 (height 10: footer at 9, en at 8, ko at 7)
        assert!(buf_part[(0, 7)].modifier.contains(Modifier::BOLD));
        assert!(!buf_part[(0, 7)].modifier.contains(Modifier::DIM));
        assert!(buf_part[(0, 8)].modifier.contains(Modifier::DIM));

        // 3. Past Done (normal), Past Pending (DIM), Past Failed (DIM), Current Done (BOLD)
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(1, "Past done.", Some("지난 완료."), EntryState::Done),
            mk_entry(
                2,
                "Past partial.",
                Some("지난 중간 번역."),
                EntryState::Translating,
            ),
            mk_entry(3, "Failed source.", None, EntryState::Failed),
            mk_entry(
                4,
                "Current finished.",
                Some("현재 완료 문장."),
                EntryState::Done,
            ),
        ]));
        let buf_done = render_to_buffer(&mut st, 80, 15);
        assert_no_background_colors_and_only_allowed_fg(&buf_done);
        let text_done = buffer_to_text(&buf_done);
        assert!(text_done.contains("지난 완료."));
        assert!(text_done.contains("지난 중간 번역."));
        assert!(text_done.contains("번역 실패"));
        assert!(text_done.contains("현재 완료 문장."));
        assert!(text_done.contains("Current finished."));

        // Height 15 -> footer at row 14; 4 entries = 11 lines anchored at row 3..13:
        // row 3: 지난 완료. (normal), row 6: 지난 중간 번역. (DIM), row 9: 번역 실패 (DIM),
        // row 12: 현재 완료 문장. (BOLD), row 13: Current finished. (DIM).
        assert!(!buf_done[(0, 3)].modifier.contains(Modifier::BOLD));
        assert!(!buf_done[(0, 3)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(0, 6)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(0, 9)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(0, 12)].modifier.contains(Modifier::BOLD));
        assert!(buf_done[(0, 13)].modifier.contains(Modifier::DIM));

        // 4. Current Failed entry renders "번역 실패" in DIM (not BOLD).
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            5,
            "Current failed source.",
            None,
            EntryState::Failed,
        )));
        let buf_cur_fail = render_to_buffer(&mut st, 80, 15);
        assert!(buf_cur_fail[(0, 12)].modifier.contains(Modifier::DIM));
        assert!(!buf_cur_fail[(0, 12)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn renders_all_three_source_statuses_and_notice() {
        let mut st = TuiState::new(UtcOffset::UTC);

        // Starting
        st.apply_update(UiUpdate::Source(SourceStatus::Starting));
        let b1 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b1).contains("라이브 캡션 연결 중…"));

        // Lost
        st.apply_update(UiUpdate::Source(SourceStatus::Lost {
            reason: "closed".to_string(),
        }));
        let b2 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b2).contains("라이브 캡션이 끊겼습니다. 다시 연결 중…"));

        // Unavailable (ANSI Red)
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "없음".to_string(),
        }));
        let b3 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b3).contains("라이브 캡션을 사용할 수 없습니다: 없음"));
        assert_eq!(b3[(0, 8)].fg, Color::Red);

        // Ready clears source banner -> Notice visible
        st.apply_update(UiUpdate::Source(SourceStatus::Ready));
        st.apply_update(UiUpdate::Notice("설정 파일 경고".to_string()));
        let b4 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b4).contains("설정 파일 경고"));
        assert_eq!(b4[(0, 8)].fg, Color::Reset);
    }

    #[test]
    fn renders_all_five_reply_states_and_copied_indicator() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));

        // 1. Idle
        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let b_idle = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_idle).contains("Enter 답변 · q 종료"));

        // 2. Generating (spinner + "추천 중", no ellipsis)
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: "partial".to_string(),
        }));
        let b_gen = render_to_buffer(&mut st, 80, 20);
        assert_no_background_colors_and_only_allowed_fg(&b_gen);
        let t_gen = buffer_to_text(&b_gen);
        assert!(t_gen.contains("추천 중"));
        assert!(!t_gen.contains("추천 중…"));
        assert!(BRAILLE_SIX.symbols.iter().any(|sym| t_gen.contains(sym)));

        // 3. Structured + copied indicator
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
        let b_struct = render_to_buffer(&mut st, 80, 20);
        assert_no_background_colors_and_only_allowed_fg(&b_struct);
        let t_struct = buffer_to_text(&b_struct);
        assert!(t_struct.contains("────"));
        assert!(t_struct.contains("1 Doing great, thanks!"));
        assert!(t_struct.contains("잘 지내, 고마워!"));
        assert!(t_struct.contains("1-3 복사 · Enter 다시 · Esc 닫기"));

        let now = Instant::now();
        let _ = st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), now);
        let b_copied = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_copied).contains("Doing great, thanks! 복사됨"));

        // 4. Raw
        st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
            raw: "아직 충분한 문맥이 없습니다.".to_string(),
            parsed: None,
            usage: Usage::default(),
        })));
        let b_raw = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_raw).contains("아직 충분한 문맥이 없습니다."));

        // 5. Failed (ANSI Red)
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "최근 자막이 없습니다.".to_string(),
        }));
        let b_fail = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_fail).contains("오류: 최근 자막이 없습니다."));
        assert_eq!(b_fail[(0, 18)].fg, Color::Red);
    }

    #[test]
    fn renders_cleanly_across_widths_40_80_120_and_heights_10_30() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(
                1,
                "First sentence for layout width testing across terminals.",
                Some("여러 터미널 폭에서 줄바꿈을 확인하기 위한 첫 번째 문장입니다."),
                EntryState::Done,
            ),
            mk_entry(
                2,
                "Second active sentence right at the bottom.",
                Some("화면 맨 아래에 강조되어 보이는 현재 문장입니다."),
                EntryState::Done,
            ),
        ]));
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));

        for width in [40u16, 80, 120] {
            for height in [10u16, 30] {
                let buf = render_to_buffer(&mut st, width, height);
                assert_no_background_colors_and_only_allowed_fg(&buf);
                let text = buffer_to_text(&buf);
                assert!(
                    text.contains("오늘 $0.05"),
                    "cost missing at {width}x{height}:\n{text}"
                );
            }
        }

        // Narrow footer widths shrink key hints first using the same IME-safe keys, preserving cost.
        let w40_open = render_to_buffer(&mut st, 40, 10);
        let w40_text = buffer_to_text(&w40_open);
        assert!(w40_text.contains("오늘 $0.05"));
        assert!(w40_text.contains("1-3 복사 · Enter · Esc"));

        let narrow = render_to_buffer(&mut st, 18, 10);
        assert!(buffer_to_text(&narrow).contains("오늘 $0.05"));

        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let w24_idle = render_to_buffer(&mut st, 24, 10);
        let w24_text = buffer_to_text(&w24_idle);
        assert!(w24_text.contains("오늘 $0.05"));
        assert!(w24_text.contains("Enter · q"));
    }

    #[test]
    fn custom_current_sentence_renderer_plugs_in_without_layout_changes() {
        struct TallMockRenderer;
        impl CurrentSentenceRenderer for TallMockRenderer {
            fn measure_height(&self, _input: CurrentSentenceInput<'_>) -> usize {
                4
            }
            fn render(
                &self,
                input: CurrentSentenceInput<'_>,
                area: Rect,
                skip_rows: usize,
                buf: &mut Buffer,
            ) {
                let rows = [
                    format!("BIG-TOP: {}", input.korean),
                    format!("BIG-BOT: {}", input.korean),
                    String::new(),
                    input.english.to_string(),
                ];
                for (i, line) in rows
                    .iter()
                    .skip(skip_rows)
                    .take(usize::from(area.height))
                    .enumerate()
                {
                    buf.set_stringn(
                        area.x,
                        area.y + i as u16,
                        line,
                        usize::from(area.width),
                        Style::default(),
                    );
                }
            }
        }

        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Plugged in.",
            Some("교체 가능"),
            EntryState::Done,
        )));

        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        let custom = TallMockRenderer;
        terminal
            .draw(|frame| render_tui(frame, &mut st, &custom))
            .expect("draw");
        let text = buffer_to_text(terminal.backend().buffer());
        assert!(text.contains("BIG-TOP: 교체 가능"));
        assert!(text.contains("BIG-BOT: 교체 가능"));
        assert!(text.contains("Plugged in."));
    }

    #[test]
    fn renders_spinner_left_of_generating_label_at_widths_40_and_80() {
        // Verify every BRAILLE_SIX symbol is exactly 1 terminal cell wide.
        for sym in BRAILLE_SIX.symbols {
            assert_eq!(
                display_width(sym),
                1,
                "spinner symbol {sym:?} must be 1 cell wide"
            );
        }

        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));

        for width in [40u16, 80u16] {
            let buf = render_to_buffer(&mut st, width, 10);
            assert_no_background_colors_and_only_allowed_fg(&buf);

            let footer_y = 9u16;
            let text = buffer_to_text(&buf);
            let sym0 = BRAILLE_SIX.symbols[0];
            let expected = format!("{sym0} 추천 중 · q 종료");
            assert!(
                text.contains(&expected),
                "expected {expected:?} at width={width}, got:\n{text}"
            );
            assert!(!text.contains("추천 중…"));

            // Spinner cell is placed right-aligned before " 추천 중 · q 종료" and styled DIM.
            let expected_w = display_width(&expected) as u16;
            let spinner_x = width - expected_w;
            assert_eq!(buf[(spinner_x, footer_y)].symbol(), sym0);
            assert!(buf[(spinner_x, footer_y)].modifier.contains(Modifier::DIM));
            assert_eq!(buf[(spinner_x, footer_y)].fg, Color::Reset);
            assert_eq!(buf[(spinner_x, footer_y)].bg, Color::Reset);
            assert_eq!(buf[(spinner_x + 1, footer_y)].symbol(), " ");
            assert_eq!(buf[(spinner_x + 2, footer_y)].symbol(), "추");
        }

        // Advancing 100ms rotates the spinner to the next BRAILLE_SIX frame.
        let later = Instant::now() + std::time::Duration::from_millis(120);
        assert!(st.tick(later));
        let buf_next = render_to_buffer(&mut st, 80, 10);
        let expected_next = format!("{} 추천 중 · q 종료", BRAILLE_SIX.symbols[1]);
        assert!(buffer_to_text(&buf_next).contains(&expected_next));
    }

    #[test]
    fn renders_scrollbar_only_when_scrolled_up_and_reserves_rightmost_column() {
        let entries: Vec<LogEntry> = (1..=15)
            .map(|i| {
                mk_entry(
                    i,
                    &format!("Sentence number {i:02} with enough words to test wrapping cleanly."),
                    Some(&format!(
                        "{i:02}번 문장입니다. 오른쪽 한 칸 여백과 줄바꿈 폭을 확인합니다."
                    )),
                    EntryState::Done,
                )
            })
            .collect();

        for width in [40u16, 80u16, 120u16] {
            let height = 12u16;
            let history_h = height - 1; // 11 rows above footer
            let right_col = width - 1;
            let mut st = TuiState::new(UtcOffset::UTC);
            st.apply_update(UiUpdate::HistoryLoaded(entries.clone()));

            // (a) Following mode: rightmost column in history area is completely blank.
            let buf_follow = render_to_buffer(&mut st, width, height);
            assert_no_background_colors_and_only_allowed_fg(&buf_follow);
            for y in 0..history_h {
                assert_eq!(
                    buf_follow[(right_col, y)].symbol(),
                    " ",
                    "expected blank scrollbar col while following at ({right_col},{y}), width={width}"
                );
            }

            // (b) Scroll all the way to the top -> thumb visible near top, DIM, no track/arrows.
            let now = Instant::now();
            for _ in 0..10 {
                let _ = st.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), now);
            }
            assert!(!st.is_following());
            assert_eq!(st.scroll_top(), 0);
            let buf_top = render_to_buffer(&mut st, width, height);
            assert_no_background_colors_and_only_allowed_fg(&buf_top);

            let top_thumb_rows: Vec<u16> = (0..history_h)
                .filter(|&y| buf_top[(right_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(
                !top_thumb_rows.is_empty(),
                "expected scrollbar thumb at top for width={width}"
            );
            assert_eq!(top_thumb_rows[0], 0);
            for y in 0..history_h {
                let cell = &buf_top[(right_col, y)];
                if cell.symbol() == SCROLLBAR_THUMB_SYMBOL {
                    assert!(cell.modifier.contains(Modifier::DIM));
                    assert_eq!(cell.fg, Color::Reset);
                } else {
                    assert_eq!(
                        cell.symbol(),
                        " ",
                        "non-thumb scrollbar cells must be blank (no track/arrows)"
                    );
                }
            }

            // Scroll down into the middle -> thumb moves downward from top.
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            assert!(!st.is_following());
            let buf_mid = render_to_buffer(&mut st, width, height);
            let mid_thumb_rows: Vec<u16> = (0..history_h)
                .filter(|&y| buf_mid[(right_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(!mid_thumb_rows.is_empty());
            assert!(
                mid_thumb_rows[0] > top_thumb_rows[0],
                "expected thumb to move down from {:?} to {:?} at width={width}",
                top_thumb_rows,
                mid_thumb_rows
            );

            // (c) End returns to follow mode -> scrollbar disappears completely.
            let _ = st.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), now);
            assert!(st.is_following());
            let buf_end = render_to_buffer(&mut st, width, height);
            for y in 0..history_h {
                assert_eq!(
                    buf_end[(right_col, y)].symbol(),
                    " ",
                    "expected scrollbar to vanish after End at ({right_col},{y}), width={width}"
                );
            }
        }

        // (d) Verify CurrentSentenceRenderer receives reserved width (area.width - 1).
        struct WidthCapturingRenderer {
            seen_width: std::cell::Cell<u16>,
        }
        impl CurrentSentenceRenderer for WidthCapturingRenderer {
            fn measure_height(&self, input: CurrentSentenceInput<'_>) -> usize {
                self.seen_width.set(input.width);
                1
            }
            fn render(
                &self,
                input: CurrentSentenceInput<'_>,
                area: Rect,
                _skip_rows: usize,
                _buf: &mut Buffer,
            ) {
                assert_eq!(input.width, area.width);
                self.seen_width.set(input.width);
            }
        }
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Width check.",
            Some("폭 확인"),
            EntryState::Done,
        )));
        let cap = WidthCapturingRenderer {
            seen_width: std::cell::Cell::new(0),
        };
        let backend = TestBackend::new(80, 10);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| render_tui(frame, &mut st, &cap))
            .expect("draw");
        assert_eq!(cap.seen_width.get(), 79);
    }
}
