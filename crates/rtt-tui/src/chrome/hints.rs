//! Bottom border key hints and frameless narrow-window footer rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::StatefulWidget;
use throbber_widgets_tui::{Throbber, WhichUse, BRAILLE_SIX};

use crate::chrome::ctx::RenderCtx;
use crate::chrome::StyledSpanLine;
use crate::hit::{HitMap, HitTarget};
use crate::key_config::{RuntimeKeymap, DEFAULT_KEYMAP};
use crate::keymap::{self, HintItem, KeyContext};
use crate::state::ActiveTab;
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width};

/// Snapshot of state flags used by [`render_bottom_border_hints`].
pub(crate) struct BorderHintState<'a> {
    pub(crate) context: KeyContext,
    pub(crate) active_tab: ActiveTab,
    pub(crate) lang_panel_open: bool,
    pub(crate) settings_subview_open: bool,
    pub(crate) keymap: &'a RuntimeKeymap,
}

impl BorderHintState<'static> {
    /// Builds a [`BorderHintState`] for a non-panel/non-subview context using default bindings.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn for_context(context: KeyContext, active_tab: ActiveTab) -> Self {
        Self {
            context,
            active_tab,
            lang_panel_open: false,
            settings_subview_open: false,
            keymap: &DEFAULT_KEYMAP,
        }
    }
}

pub(crate) type HintSegment = (&'static str, bool, Option<HitTarget>);

/// Expands a slice of [`HintItem`]s into renderable [`HintSegment`]s using `keymap`.
#[must_use]
pub(crate) fn expand_hint_items_with(
    keymap: &RuntimeKeymap,
    ctx: KeyContext,
    items: &[HintItem],
) -> Vec<HintSegment> {
    let mut out = Vec::with_capacity(items.len().saturating_mul(2));
    for &item in items {
        match item {
            HintItem::Full(id) => {
                if let Some(binding) = keymap.find_binding(ctx, id) {
                    let target = binding.click_target();
                    out.push((binding.hint_key, true, target));
                    if !binding.hint_label.is_empty() {
                        out.push((binding.hint_label, false, target));
                    }
                }
            }
            HintItem::WithLabel(id, label) => {
                if let Some(binding) = keymap.find_binding(ctx, id) {
                    let target = binding.click_target();
                    out.push((binding.hint_key, true, target));
                    if !label.is_empty() {
                        out.push((label, false, target));
                    }
                }
            }
            HintItem::KeyOnly(id) => {
                if let Some(binding) = keymap.find_binding(ctx, id) {
                    out.push((binding.hint_key, true, binding.click_target()));
                }
            }
            HintItem::Sep => out.push((" · ", false, None)),
            HintItem::Text(text) => out.push((text, false, None)),
        }
    }
    out
}

/// Expands a slice of [`HintItem`]s using the default static keymap.
#[must_use]
pub(crate) fn expand_hint_items(ctx: KeyContext, items: &[HintItem]) -> Vec<HintSegment> {
    expand_hint_items_with(&DEFAULT_KEYMAP, ctx, items)
}

/// Selects the first (widest) keymap hint candidate for `ctx` at `inner_w` that fits `max_width`.
#[must_use]
pub(crate) fn select_hint_candidate_with(
    keymap: &RuntimeKeymap,
    ctx: KeyContext,
    inner_w: usize,
    max_width: usize,
) -> Option<Vec<HintSegment>> {
    let candidates = keymap::hint_candidates(ctx, inner_w);
    if candidates.is_empty() {
        return None;
    }
    candidates.iter().find_map(|items| {
        let segs = expand_hint_items_with(keymap, ctx, items);
        (border_hint_segments_width(&segs) <= max_width).then_some(segs)
    })
}

/// Selects the first (widest) keymap hint candidate fitting `max_width`, or the shortest candidate
/// if none fits (used by inline pane hints such as F10 LangPanel and Settings sub-views).
#[must_use]
pub(crate) fn select_hint_candidate_or_shortest(
    ctx: KeyContext,
    inner_w: usize,
    max_width: usize,
) -> Vec<HintSegment> {
    let candidates = keymap::hint_candidates(ctx, inner_w);
    let Some(last) = candidates.last() else {
        return Vec::new();
    };
    candidates
        .iter()
        .find_map(|items| {
            let segs = expand_hint_items(ctx, items);
            (border_hint_segments_width(&segs) <= max_width).then_some(segs)
        })
        .unwrap_or_else(|| expand_hint_items(ctx, last))
}

fn render_border_hint_segments(
    area: Rect,
    y: u16,
    trailing_rule: usize,
    segments: &[HintSegment],
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let rule = ctx.theme.rule();
    let hint_w = border_hint_segments_width(segments);
    let padded_w = hint_w.saturating_add(2);
    let start_x = area
        .x
        .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
        .saturating_sub(padded_w as u16);

    let mut spans: StyledSpanLine = Vec::with_capacity(segments.len() + 2);
    spans.push((" ".to_string(), rule));
    spans.extend(border_hint_segments_to_spans(segments, ctx.theme));
    spans.push((" ".to_string(), rule));
    render_span_line_clipped(start_x, y, padded_w, &spans, buf);
    register_hint_segment_hits(start_x.saturating_add(1), y, hint_w, segments, ctx.hit_map);
}

fn render_border_spinner_hints(
    area: Rect,
    trailing_rule: usize,
    max_hint_w: usize,
    hint_state: &BorderHintState<'_>,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    const SPINNER_PREFIX_W: usize = 2;
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));
    let key_ctx = hint_state.context;
    let candidates = keymap::hint_candidates(key_ctx, inner_w);
    let Some(segments) = candidates.iter().find_map(|items| {
        let segs = expand_hint_items_with(hint_state.keymap, key_ctx, items);
        (SPINNER_PREFIX_W.saturating_add(border_hint_segments_width(&segs)) <= max_hint_w)
            .then_some(segs)
    }) else {
        return;
    };

    let rule = ctx.theme.rule();
    let muted = ctx.theme.muted();
    let label_w = border_hint_segments_width(&segments);
    let total_w = SPINNER_PREFIX_W.saturating_add(label_w);
    let padded_w = total_w.saturating_add(2);
    let start_x = area
        .x
        .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
        .saturating_sub(padded_w as u16);

    buf.set_stringn(start_x, y, " ", 1, rule);
    let throbber = Throbber::default()
        .style(muted)
        .throbber_style(muted)
        .throbber_set(BRAILLE_SIX)
        .use_type(WhichUse::Spin);
    StatefulWidget::render(
        throbber,
        Rect::new(start_x.saturating_add(1), y, SPINNER_PREFIX_W as u16, 1),
        buf,
        ctx.throbber,
    );
    let text_x = start_x.saturating_add(1 + SPINNER_PREFIX_W as u16);
    let spans = border_hint_segments_to_spans(&segments, ctx.theme);
    render_span_line_clipped(text_x, y, label_w, &spans, buf);
    register_hint_segment_hits(text_x, y, label_w, &segments, ctx.hit_map);
    buf.set_stringn(start_x.saturating_add(1 + total_w as u16), y, " ", 1, rule);
}

pub(crate) fn border_hint_segments_width(segments: &[HintSegment]) -> usize {
    segments
        .iter()
        .map(|(text, _, _)| display_width(text))
        .sum()
}

pub(crate) fn border_hint_segments_to_spans(
    segments: &[HintSegment],
    theme: Theme,
) -> StyledSpanLine {
    segments
        .iter()
        .map(|(text, is_key, _)| {
            let style = if *is_key { theme.body() } else { theme.muted() };
            ((*text).to_string(), style)
        })
        .collect()
}

pub(crate) fn register_hint_segment_hits(
    start_x: u16,
    y: u16,
    max_width: usize,
    segments: &[HintSegment],
    hit_map: &mut HitMap,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for &(text, _, target) in segments {
        if cursor >= max_width {
            break;
        }
        let w = display_width(text).min(max_width.saturating_sub(cursor));
        if w > 0 {
            let cell_x = start_x.saturating_add(cursor as u16);
            let w_u16 = w as u16;
            match (active_hit, target) {
                (Some((hx, hw, ht)), Some(t)) if ht == t && hx.saturating_add(hw) == cell_x => {
                    active_hit = Some((hx, hw.saturating_add(w_u16), ht));
                }
                (prev, next) => {
                    if let Some((hx, hw, ht)) = prev {
                        hit_map.push(Rect::new(hx, y, hw, 1), ht);
                    }
                    active_hit = next.map(|t| (cell_x, w_u16, t));
                }
            }
            cursor = cursor.saturating_add(w);
        }
    }
    if let Some((hx, hw, ht)) = active_hit {
        hit_map.push(Rect::new(hx, y, hw, 1), ht);
    }
}

pub(crate) fn render_bottom_border_hints(
    area: Rect,
    hint_state: &BorderHintState<'_>,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let rule = ctx.theme.rule();
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));

    buf.set_stringn(area.x, y, "╰", 1, rule);
    buf.set_stringn(
        area.x.saturating_add(area.width.saturating_sub(1)),
        y,
        "╯",
        1,
        rule,
    );
    if inner_w > 0 {
        buf.set_stringn(
            area.x.saturating_add(1),
            y,
            "─".repeat(inner_w),
            inner_w,
            rule,
        );
    }

    // Reserve 1 "─" before `╯` and 1 leading/trailing space around hints inside `inner_w`.
    let trailing_rule = 1usize;
    let max_hint_w = inner_w.saturating_sub(trailing_rule.saturating_add(2));
    if max_hint_w == 0 {
        return;
    }

    if (hint_state.active_tab == ActiveTab::Live && hint_state.lang_panel_open)
        || (hint_state.active_tab == ActiveTab::Settings && hint_state.settings_subview_open)
    {
        // F10 language panel and Settings sub-views display their own key hints inside the pane.
        return;
    }

    if hint_state.context == KeyContext::LiveReplyGenerating {
        render_border_spinner_hints(area, trailing_rule, max_hint_w, hint_state, ctx, buf);
        return;
    }

    if let Some(segments) =
        select_hint_candidate_with(hint_state.keymap, hint_state.context, inner_w, max_hint_w)
    {
        render_border_hint_segments(area, y, trailing_rule, &segments, ctx, buf);
    }
}

/// R3b footer used only in frameless narrow mode (`width < 40` or `height < 10`).
pub(crate) fn render_frameless_footer(
    area: Rect,
    cost_text: &str,
    key_ctx: KeyContext,
    keymap: &RuntimeKeymap,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let muted = ctx.theme.muted();
    let cost = truncate_to_width(cost_text, width);
    let cost_w = display_width(&cost);
    buf.set_stringn(area.x, area.y, &cost, width, muted);

    let available_for_hint = width.saturating_sub(cost_w.saturating_add(1));
    if available_for_hint == 0 {
        return;
    }

    let candidates = keymap::frameless_hint_candidates(key_ctx);
    if key_ctx == KeyContext::LiveReplyGenerating {
        render_frameless_spinner_hint(area, cost_w, available_for_hint, key_ctx, keymap, ctx, buf);
        return;
    }

    let Some(last) = candidates.last() else {
        return;
    };
    if let Some(segments) = candidates.iter().find_map(|items| {
        let segs = expand_hint_items_with(keymap, key_ctx, items);
        (border_hint_segments_width(&segs) <= available_for_hint).then_some(segs)
    }) {
        let hint_w = border_hint_segments_width(&segments);
        let hint_x = area.x.saturating_add(width.saturating_sub(hint_w) as u16);
        let spans = border_hint_segments_to_spans(&segments, ctx.theme);
        render_span_line_clipped(hint_x, area.y, hint_w, &spans, buf);
    } else {
        let shortest = expand_hint_items_with(keymap, key_ctx, last);
        let spans = border_hint_segments_to_spans(&shortest, ctx.theme);
        let hint_x = area
            .x
            .saturating_add(width.saturating_sub(available_for_hint) as u16);
        render_span_line_clipped(hint_x, area.y, available_for_hint, &spans, buf);
    }
}

fn render_frameless_spinner_hint(
    area: Rect,
    cost_w: usize,
    available_for_hint: usize,
    key_ctx: KeyContext,
    keymap: &RuntimeKeymap,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    const SPINNER_PREFIX_W: usize = 2;
    let width = usize::from(area.width);
    let candidates = keymap::frameless_hint_candidates(key_ctx);
    let muted = ctx.theme.muted();
    if let Some(segments) = candidates.iter().find_map(|items| {
        let segs = expand_hint_items_with(keymap, key_ctx, items);
        (SPINNER_PREFIX_W.saturating_add(border_hint_segments_width(&segs)) <= available_for_hint)
            .then_some(segs)
    }) {
        let label_w = border_hint_segments_width(&segments);
        let total_w = SPINNER_PREFIX_W.saturating_add(label_w);
        let hint_x = area.x.saturating_add(width.saturating_sub(total_w) as u16);

        let throbber = Throbber::default()
            .style(muted)
            .throbber_style(muted)
            .throbber_set(BRAILLE_SIX)
            .use_type(WhichUse::Spin);
        StatefulWidget::render(
            throbber,
            Rect::new(hint_x, area.y, SPINNER_PREFIX_W as u16, 1),
            buf,
            ctx.throbber,
        );

        let spans = border_hint_segments_to_spans(&segments, ctx.theme);
        render_span_line_clipped(
            hint_x.saturating_add(SPINNER_PREFIX_W as u16),
            area.y,
            label_w,
            &spans,
            buf,
        );
    } else {
        let throbber = Throbber::default()
            .throbber_set(BRAILLE_SIX)
            .use_type(WhichUse::Spin);
        let sym = throbber.to_symbol_span(ctx.throbber);
        let shortest_label: String = candidates
            .last()
            .map(|items| {
                expand_hint_items_with(keymap, key_ctx, items)
                    .iter()
                    .map(|(text, _, _)| *text)
                    .collect()
            })
            .unwrap_or_default();
        let combined = format!("{}{shortest_label}", sym.content);
        let truncated = truncate_to_width(&combined, available_for_hint);
        let trunc_w = display_width(&truncated);
        if trunc_w > 0 && cost_w.saturating_add(1).saturating_add(trunc_w) <= width {
            let hint_x = area.x.saturating_add(width.saturating_sub(trunc_w) as u16);
            buf.set_stringn(hint_x, area.y, &truncated, trunc_w, muted);
        }
    }
}
