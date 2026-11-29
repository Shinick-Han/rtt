//! Playback screen transcript and progress bar rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_core::Speaker;
use rtt_session_core::{PlayerStatus, TranscriptLine};

use crate::chrome::{render_scrollbar, StyledSpanLine};
use crate::hit::{HitMap, HitTarget, ScrollTarget};
use crate::state::{format_duration_compact, TuiState};
use crate::theme::Theme;
use crate::wrap::{
    dialogue_item_width, display_width, render_span_line_clipped, truncate_to_width,
    wrap_right_aligned, wrap_text,
};

struct RenderedPlayerLine {
    item_idx: Option<usize>,
    text: String,
    x_offset: usize,
    style: Style,
    selected_bg: bool,
}

struct PlayerProgress {
    position_ms: u64,
    duration_ms: Option<u64>,
    playing: bool,
    finished: bool,
}

/// Renders the Player screen (U-8) inside the frame:
/// - Top row: session title (+ live_transcribing badge)
/// - Middle rows: transcript list (translation on top, source below; current line `primary_bold`,
///   selected line `selected` background, others `body`/`muted`; or `"No transcript"`)
/// - Bottom row: progress bar (`━` elapsed `body`, `─` remaining `rule`, right-aligned `MM:SS / MM:SS`)
pub(crate) fn render_player_content(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    state.set_player_scrollbar_metrics(Rect::default(), 0);
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    let PlayerStatus::Open {
        title,
        duration_ms,
        position_ms,
        playing,
        finished,
        current_line,
        live_transcribing,
        ..
    } = state.player_status().clone()
    else {
        let msg = truncate_to_width("No playback open", usize::from(text_area.width));
        buf.set_stringn(
            text_area.x,
            text_area.y,
            &msg,
            usize::from(text_area.width),
            theme.muted(),
        );
        return;
    };

    let width = usize::from(text_area.width);
    let muted = theme.muted();
    let primary_bold = theme.primary_bold();

    // Row 0: Title (+ live_transcribing indicator when active).
    let mut top_y = text_area.y;
    let mut rem_h = text_area.height;
    let mut title_spans: StyledSpanLine = vec![(title, primary_bold)];
    if live_transcribing {
        title_spans.push((" · Transcribing live".to_string(), muted));
    }
    render_span_line_clipped(text_area.x, top_y, width, &title_spans, buf);
    top_y = top_y.saturating_add(1);
    rem_h = rem_h.saturating_sub(1);

    if rem_h == 0 {
        return;
    }

    // Optional bottom alert row (SessionUpdate::Notice / Error).
    if let Some(alert) = state.session_alert().cloned() {
        let alert_y = top_y.saturating_add(rem_h.saturating_sub(1));
        let style = if alert.is_error {
            theme.danger()
        } else {
            muted
        };
        let clipped = truncate_to_width(&alert.text, width);
        buf.set_stringn(text_area.x, alert_y, &clipped, width, style);
        rem_h = rem_h.saturating_sub(1);
        if rem_h == 0 {
            return;
        }
    }

    // Progress bar row at the bottom of the Player content area (U-8).
    let bar_y = top_y.saturating_add(rem_h.saturating_sub(1));
    render_player_progress_bar(
        Rect::new(text_area.x, bar_y, text_area.width, 1),
        PlayerProgress {
            position_ms,
            duration_ms,
            playing,
            finished,
        },
        theme,
        state.hit_map_mut(),
        buf,
    );
    rem_h = rem_h.saturating_sub(1);

    if rem_h == 0 {
        return;
    }

    // Blank spacer below title when height allows.
    if rem_h >= 3 {
        top_y = top_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }

    let list_h = usize::from(rem_h);
    if state.player_transcript().is_empty() {
        let _ = state.sync_player_scroll(0, list_h, None);
        let msg = truncate_to_width("No transcript", width);
        buf.set_stringn(text_area.x, top_y, &msg, width, muted);
        return;
    }

    let is_following = state.is_player_following();
    let selected_item = state.player_selected();
    let (lines, item_ranges) = build_player_transcript_lines(
        state.player_transcript(),
        current_line,
        is_following,
        selected_item,
        width,
        theme,
    );

    let focus_idx = if is_following {
        current_line.or_else(|| {
            if live_transcribing {
                item_ranges.len().checked_sub(1)
            } else {
                None
            }
        })
    } else {
        Some(selected_item.min(item_ranges.len().saturating_sub(1)))
    };
    let focus_range = focus_idx.and_then(|i| item_ranges.get(i).copied());

    let scroll_top = state.sync_player_scroll(lines.len(), list_h, focus_range);
    draw_player_transcript_lines(
        Rect::new(text_area.x, top_y, text_area.width, rem_h),
        Rect::new(sb_area.x, top_y, 1, rem_h),
        &lines,
        scroll_top,
        state,
        buf,
    );
}

/// Builds virtual wrapped transcript lines and per-item line spans for focus scrolling (U-8, MU-5).
fn build_player_transcript_lines(
    transcript: &[TranscriptLine],
    current_line: Option<usize>,
    is_following: bool,
    selected_item: usize,
    width: usize,
    theme: Theme,
) -> (Vec<RenderedPlayerLine>, Vec<(usize, usize)>) {
    let muted = theme.muted();
    let body = theme.body();
    let primary_bold = theme.primary_bold();

    let dialogue_mode = transcript.iter().any(|item| item.speaker.is_some());
    let left_item_w = if dialogue_mode {
        dialogue_item_width(width)
    } else {
        width
    };
    let highlight_idx = if dialogue_mode {
        current_line.and_then(|cur| {
            let bound = cur.min(transcript.len().saturating_sub(1));
            transcript[..=bound]
                .iter()
                .rposition(|l| l.speaker != Some(Speaker::Me))
        })
    } else {
        current_line
    };

    let mut lines: Vec<RenderedPlayerLine> = Vec::new();
    let mut item_ranges: Vec<(usize, usize)> = Vec::with_capacity(transcript.len());

    for (idx, item) in transcript.iter().enumerate() {
        if idx > 0 {
            lines.push(RenderedPlayerLine {
                item_idx: None,
                text: String::new(),
                x_offset: 0,
                style: Style::default(),
                selected_bg: false,
            });
        }
        let start = lines.len();
        let is_selected = !is_following && selected_item == idx;
        let is_me = dialogue_mode && item.speaker == Some(Speaker::Me);

        if is_me {
            // MU-4 / MU-5: Me lines right-aligned; English on top in body, optional Korean below in muted, no bold.
            for aligned in wrap_right_aligned(&item.source, width) {
                lines.push(RenderedPlayerLine {
                    item_idx: Some(idx),
                    text: aligned.text,
                    x_offset: aligned.x_offset,
                    style: body,
                    selected_bg: is_selected,
                });
            }
            if let Some(ref ko) = item.translation {
                if !ko.is_empty() {
                    for aligned in wrap_right_aligned(ko, width) {
                        lines.push(RenderedPlayerLine {
                            item_idx: Some(idx),
                            text: aligned.text,
                            x_offset: aligned.x_offset,
                            style: muted,
                            selected_bg: is_selected,
                        });
                    }
                }
            }
        } else {
            let is_current = highlight_idx == Some(idx);
            if let Some(ref ko) = item.translation {
                if !ko.is_empty() {
                    let ko_style = if is_current { primary_bold } else { body };
                    for wrapped in wrap_text(ko, left_item_w) {
                        lines.push(RenderedPlayerLine {
                            item_idx: Some(idx),
                            text: wrapped,
                            x_offset: 0,
                            style: ko_style,
                            selected_bg: is_selected,
                        });
                    }
                }
            }

            let en_style = if is_current && item.translation.as_deref().is_none_or(str::is_empty) {
                primary_bold
            } else {
                muted
            };
            for wrapped in wrap_text(&item.source, left_item_w) {
                lines.push(RenderedPlayerLine {
                    item_idx: Some(idx),
                    text: wrapped,
                    x_offset: 0,
                    style: en_style,
                    selected_bg: is_selected,
                });
            }
        }
        let end = lines.len();
        item_ranges.push((start, end));
    }

    (lines, item_ranges)
}

fn draw_player_transcript_lines(
    list_area: Rect,
    sb_area: Rect,
    lines: &[RenderedPlayerLine],
    scroll_top: usize,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    let selected_style = theme.selected();
    let width = usize::from(list_area.width);
    let list_h = usize::from(list_area.height);
    let total_lines = lines.len();

    for (row_offset, line) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = list_area.y.saturating_add(row_offset as u16);
        if line.selected_bg {
            for dx in 0..list_area.width {
                buf[(list_area.x.saturating_add(dx), y)].set_style(selected_style);
            }
        }
        if !line.text.is_empty() && line.x_offset < width {
            let draw_style = if line.selected_bg {
                line.style.patch(selected_style)
            } else {
                line.style
            };
            let avail_w = width.saturating_sub(line.x_offset);
            buf.set_stringn(
                list_area.x.saturating_add(line.x_offset as u16),
                y,
                &line.text,
                avail_w,
                draw_style,
            );
        }
        if let Some(item_idx) = line.item_idx {
            state.hit_map_mut().push(
                Rect::new(list_area.x, y, list_area.width, 1),
                HitTarget::PlayerLine(item_idx),
            );
        }
    }

    let top_visible_item = lines
        .iter()
        .skip(scroll_top)
        .take(list_h)
        .find_map(|l| l.item_idx)
        .unwrap_or(0);
    if total_lines > list_h {
        render_scrollbar(sb_area, total_lines, list_h, scroll_top, theme, buf);
        state
            .hit_map_mut()
            .push(sb_area, HitTarget::Scrollbar(ScrollTarget::Player));
        state.set_player_scrollbar_metrics(sb_area, top_visible_item);
    } else {
        state.set_player_scrollbar_metrics(Rect::default(), top_visible_item);
    }
}

fn render_player_progress_bar(
    area: Rect,
    progress: PlayerProgress,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let body = theme.body();
    let rule = theme.rule();
    let muted = theme.muted();

    let pos_str = format_duration_compact(progress.position_ms);
    let dur_str = progress
        .duration_ms
        .map_or_else(|| "--:--".to_string(), format_duration_compact);
    let status_tag = if progress.finished {
        "Ended"
    } else if progress.playing {
        "Playing"
    } else {
        "Paused"
    };
    let full_label = format!("{pos_str} / {dur_str} · {status_tag}");
    let short_label = format!("{pos_str} / {dur_str}");

    let label = if display_width(&full_label).saturating_add(4) <= width {
        full_label
    } else {
        short_label
    };
    let label_w = display_width(&label);

    if label_w >= width {
        let clipped = truncate_to_width(&label, width);
        buf.set_stringn(area.x, area.y, &clipped, width, muted);
        return;
    }

    let bar_w = width.saturating_sub(label_w.saturating_add(1));
    if bar_w > 0 {
        let filled = match progress.duration_ms {
            Some(dur) if dur > 0 => {
                let clamped = progress.position_ms.min(dur);
                ((u128::from(clamped) * (bar_w as u128)) / u128::from(dur)) as usize
            }
            _ => 0,
        }
        .min(bar_w);
        let remaining = bar_w.saturating_sub(filled);

        if filled > 0 {
            buf.set_stringn(area.x, area.y, "━".repeat(filled), filled, body);
        }
        if remaining > 0 {
            buf.set_stringn(
                area.x.saturating_add(filled as u16),
                area.y,
                "─".repeat(remaining),
                remaining,
                rule,
            );
        }

        let bar_w_u16 = bar_w as u16;
        hit_map.push(
            Rect::new(area.x, area.y, bar_w_u16, 1),
            HitTarget::PlayerProgress {
                x0: area.x,
                width: bar_w_u16,
            },
        );
    }

    let lx = area.x.saturating_add(width.saturating_sub(label_w) as u16);
    buf.set_stringn(lx, area.y, &label, label_w, muted);
}
