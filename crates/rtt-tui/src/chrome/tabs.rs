//! Top border tab bar rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::chrome::StyledSpanLine;
use crate::hit::{HitMap, HitTarget};
use crate::state::ActiveTab;
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped};

pub(crate) fn render_top_border_tabs(
    area: Rect,
    visible_tabs: &[ActiveTab],
    active_tab: ActiveTab,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let rule = theme.rule();
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));

    buf.set_stringn(area.x, y, "╭", 1, rule);
    buf.set_stringn(
        area.x.saturating_add(area.width.saturating_sub(1)),
        y,
        "╮",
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

    let mut spans: StyledSpanLine = Vec::new();
    spans.push((" ".to_string(), rule));
    let mut rel_x = 1usize;
    let inner_x0 = area.x.saturating_add(1);
    for (idx, &tab) in visible_tabs.iter().enumerate() {
        if idx > 0 {
            let sep = " · ";
            spans.push((sep.to_string(), rule));
            rel_x = rel_x.saturating_add(display_width(sep));
        }
        let style = if tab == active_tab {
            theme.primary_bold()
        } else {
            theme.muted()
        };
        let label = tab.label();
        let label_w = display_width(label);
        if rel_x < inner_w {
            let vis_w = label_w.min(inner_w.saturating_sub(rel_x));
            if vis_w > 0 {
                hit_map.push(
                    Rect::new(inner_x0.saturating_add(rel_x as u16), y, vis_w as u16, 1),
                    HitTarget::Tab(tab),
                );
            }
        }
        rel_x = rel_x.saturating_add(label_w);
        spans.push((label.to_string(), style));
    }
    spans.push((" ".to_string(), rule));
    let left_end = rel_x.saturating_add(1);

    render_span_line_clipped(inner_x0, y, inner_w, &spans, buf);

    // Right-aligned muted `Settings` trigger inside the top border when space permits
    // (leaving at least 1 `─` after the tabs and 1 `─` before `╮`, `setpop-plan` 3.1).
    let settings_label = "Settings";
    let settings_w = display_width(settings_label);
    let padded_settings_w = settings_w.saturating_add(2);
    let trailing_rule = 1usize;
    if left_end
        .saturating_add(1)
        .saturating_add(padded_settings_w)
        .saturating_add(trailing_rule)
        <= inner_w
    {
        let start_rel = inner_w
            .saturating_sub(trailing_rule)
            .saturating_sub(padded_settings_w);
        let start_x = inner_x0.saturating_add(start_rel as u16);
        let right_spans: StyledSpanLine = vec![
            (" ".to_string(), rule),
            (settings_label.to_string(), theme.muted()),
            (" ".to_string(), rule),
        ];
        render_span_line_clipped(start_x, y, padded_settings_w, &right_spans, buf);
        hit_map.push(
            Rect::new(start_x.saturating_add(1), y, settings_w as u16, 1),
            HitTarget::SettingsButton,
        );
    }
}
