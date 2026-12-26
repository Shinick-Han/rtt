//! Shared Settings dropdown layout, rendering, and simple-option dropdown state
//! (`setpop-plan` 3.3).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::{CaptionLocale, Lang, Provider};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};

use crate::chrome::ctx::RenderCtx;
use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::hit::{HitMap, HitTarget, ScrollTarget};
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::render::render_spinner_line;
use crate::screens::settings::ALL_PROVIDERS;
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width, wrap_text};

/// Maximum visible option rows inside a Settings dropdown before scrolling (`setpop-plan` 3.3).
pub const DROPDOWN_MAX_VISIBLE_ROWS: usize = 10;

const SPEECH_PACK_NOTE: &str =
    "Other languages appear after you install their speech language pack in Windows Settings";

/// One option row rendered inside a Settings dropdown (`setpop-plan` 3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropdownItem {
    /// Primary option label on the left.
    pub label: String,
    /// Optional secondary detail shown muted on the right (e.g. price or probe latency).
    pub detail: String,
    /// `false` dims the row and prevents selection by keyboard or mouse.
    pub enabled: bool,
}

impl DropdownItem {
    /// Creates an enabled item with only a primary label.
    #[must_use]
    pub fn enabled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: String::new(),
            enabled: true,
        }
    }

    /// Creates an item with explicit label, muted detail, and enabled flag.
    #[must_use]
    pub fn with_detail(label: impl Into<String>, detail: impl Into<String>, enabled: bool) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            enabled,
        }
    }
}

/// Optional top filter/header row rendered inside a dropdown box.
#[derive(Debug, Clone, Copy)]
pub struct DropdownHeader<'a> {
    /// Muted prefix label (e.g. `"Translation model  "`).
    pub prefix: &'a str,
    /// Highlighted active filter text (e.g. `"_"` or `"mini_"`).
    pub query: &'a str,
    /// Optional muted right-aligned hint (e.g. `"Type to filter"`).
    pub right_hint: &'a str,
}

/// Read-only view passed to [`render_dropdown`] (`setpop-plan` 3.3).
///
/// Option lists and footer notes are owned by the sub-view state so rendering performs zero
/// item-list allocations per frame.
pub struct DropdownView<'a> {
    /// Screen Y coordinate of the Settings row that opened this dropdown.
    pub anchor_row_y: u16,
    /// Pre-built dropdown items owned by state.
    pub items: &'a [DropdownItem],
    /// Currently highlighted index within `items`, if any.
    pub selected: Option<usize>,
    /// First visible item index within `items`.
    pub scroll_top: usize,
    /// Optional top header row (used by `ModelPicker` filter).
    pub header: Option<DropdownHeader<'a>>,
    /// Pre-built footer lines `(text, is_error)` rendered below the items.
    pub footer_lines: &'a [(String, bool)],
    /// Fallback muted row shown when `items` is empty.
    pub empty_text: Option<&'a str>,
}

/// Computed dropdown box placement and visible row capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropdownPlacement {
    /// Outer bordered rectangle of the dropdown.
    pub rect: Rect,
    /// Item viewport below the optional header.
    pub item_rect: Rect,
    /// `true` when placed below `anchor_row_y`; `false` when placed above or clamped.
    pub opened_below: bool,
    /// Number of option rows visible inside `rect`.
    pub visible_item_rows: usize,
    /// Number of footer lines visible inside `rect`.
    pub visible_footer_rows: usize,
    /// Vertical scrollbar column rectangle when items overflow `visible_item_rows`, or empty.
    pub scrollbar_rect: Rect,
}

/// Computes the dropdown rectangle inside `bounds`, preferring below `anchor_row_y` and flipping
/// above when space below is insufficient (`setpop-plan` 3.3).
#[must_use]
pub fn compute_dropdown_rect(
    bounds: Rect,
    anchor_row_y: u16,
    preferred_x: u16,
    desired_w: u16,
    desired_h: u16,
) -> DropdownPlacement {
    if bounds.width == 0 || bounds.height == 0 {
        return DropdownPlacement {
            rect: Rect::new(bounds.x, bounds.y, 0, 0),
            opened_below: true,
            visible_item_rows: 0,
            visible_footer_rows: 0,
            item_rect: Rect::default(),
            scrollbar_rect: Rect::default(),
        };
    }

    let width = desired_w.min(bounds.width).max(bounds.width.min(6));
    let max_x = bounds.x.saturating_add(bounds.width.saturating_sub(width));
    let x = preferred_x.clamp(bounds.x, max_x);

    let below_y = anchor_row_y.saturating_add(1);
    let avail_below = bounds.bottom().saturating_sub(below_y);
    let avail_above = anchor_row_y.saturating_sub(bounds.y);
    let target_h = desired_h.max(3);

    let (y, height, opened_below) = if avail_below >= target_h {
        (below_y, target_h, true)
    } else if avail_above >= target_h {
        (anchor_row_y.saturating_sub(target_h), target_h, false)
    } else if avail_below >= avail_above && avail_below >= 3 {
        (below_y, avail_below, true)
    } else if avail_above >= 3 {
        (anchor_row_y.saturating_sub(avail_above), avail_above, false)
    } else {
        (bounds.y, bounds.height.min(target_h), false)
    };

    DropdownPlacement {
        rect: Rect::new(x, y, width, height),
        opened_below,
        visible_item_rows: 0,
        visible_footer_rows: 0,
        item_rect: Rect::default(),
        scrollbar_rect: Rect::default(),
    }
}

/// Clears `rect` to default empty cells and neutralizes any wide character straddling `rect.x - 1`
/// so underlying text never bleeds into or corrupts the box border.
pub(crate) fn clear_box_area(rect: Rect, screen_left_x: u16, buf: &mut Buffer) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let end_x = rect.right().min(buf.area.right());
    let end_y = rect.bottom().min(buf.area.bottom());
    let start_x = rect.x.max(buf.area.x);
    let start_y = rect.y.max(buf.area.y);

    if start_x > screen_left_x && start_x > buf.area.x {
        let prev_x = start_x.saturating_sub(1);
        for y in start_y..end_y {
            if display_width(buf[(prev_x, y)].symbol()) > 1 {
                buf[(prev_x, y)].set_symbol(" ");
            }
        }
    }

    for y in start_y..end_y {
        for x in start_x..end_x {
            buf[(x, y)].reset();
        }
    }
}

/// Draws a plain rounded single-line border around `rect` in `theme.rule()`.
pub(crate) fn draw_rounded_box(rect: Rect, theme: Theme, buf: &mut Buffer) {
    if rect.width < 2 || rect.height < 2 {
        return;
    }
    let rule = theme.rule();
    let left_x = rect.x;
    let right_x = rect.right().saturating_sub(1);
    let top_y = rect.y;
    let bottom_y = rect.bottom().saturating_sub(1);
    let inner_w = usize::from(rect.width.saturating_sub(2));
    let horiz = "─".repeat(inner_w);

    buf.set_stringn(left_x, top_y, "╭", 1, rule);
    buf.set_stringn(right_x, top_y, "╮", 1, rule);
    if inner_w > 0 {
        buf.set_stringn(left_x.saturating_add(1), top_y, &horiz, inner_w, rule);
        buf.set_stringn(left_x.saturating_add(1), bottom_y, &horiz, inner_w, rule);
    }
    buf.set_stringn(left_x, bottom_y, "╰", 1, rule);
    buf.set_stringn(right_x, bottom_y, "╯", 1, rule);
    for y in top_y.saturating_add(1)..bottom_y {
        buf.set_stringn(left_x, y, "│", 1, rule);
        buf.set_stringn(right_x, y, "│", 1, rule);
    }
}

/// Computes the ideal box width and layout for `view`, renders it inside `bounds`, and returns the
/// resolved [`DropdownPlacement`] (including actual `visible_item_rows` for scroll syncing).
pub fn render_dropdown(
    bounds: Rect,
    preferred_x: u16,
    view: &DropdownView<'_>,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) -> DropdownPlacement {
    let desired_w = measure_dropdown_width(view, bounds.width);
    let inner_w = usize::from(desired_w.saturating_sub(4)).max(1);
    let wrapped_footer = wrap_footer_lines(view.footer_lines, inner_w);
    let header_rows = u16::from(view.header.is_some());
    let desired_item_rows = view.items.len().clamp(1, DROPDOWN_MAX_VISIBLE_ROWS) as u16;
    let footer_rows = wrapped_footer.len() as u16;
    let desired_h = 2u16
        .saturating_add(header_rows)
        .saturating_add(desired_item_rows)
        .saturating_add(footer_rows);

    let mut placement =
        compute_dropdown_rect(bounds, view.anchor_row_y, preferred_x, desired_w, desired_h);
    let rect = placement.rect;
    if rect.width < 4 || rect.height < 3 {
        return placement;
    }

    clear_box_area(rect, buf.area.x, buf);
    draw_rounded_box(rect, theme, buf);
    hit_map.push(rect, HitTarget::SettingsDropdownFrame);

    let inner_h = rect.height.saturating_sub(2);
    let inner_x = rect.x.saturating_add(2);
    let text_w_u16 = rect.width.saturating_sub(4);
    let sb_x = rect.right().saturating_sub(2);
    let mut cur_y = rect.y.saturating_add(1);
    let mut rem_h = inner_h;

    if let Some(header) = view.header {
        if rem_h > 0 {
            render_dropdown_header(inner_x, cur_y, usize::from(text_w_u16), header, theme, buf);
            cur_y = cur_y.saturating_add(1);
            rem_h = rem_h.saturating_sub(1);
        }
    }

    // Reserve at least 1 row for items (up to 3 when footer notes also need space), capped at 10.
    let reserve = u16::from(rem_h >= 2 && !wrapped_footer.is_empty());
    let min_item_rows = (view.items.len().clamp(1, 3) as u16).min(rem_h - reserve);
    let max_footer_rows = rem_h.saturating_sub(min_item_rows);
    let visible_footer_rows = (wrapped_footer.len() as u16).min(max_footer_rows);
    let visible_item_rows =
        usize::from(rem_h.saturating_sub(visible_footer_rows)).min(DROPDOWN_MAX_VISIBLE_ROWS);

    placement.visible_item_rows = visible_item_rows;
    placement.visible_footer_rows = usize::from(visible_footer_rows);

    let item_area = Rect::new(inner_x, cur_y, text_w_u16, visible_item_rows as u16);
    placement.item_rect = item_area;
    if view.items.len() > visible_item_rows && visible_item_rows > 0 && text_w_u16 > 0 {
        placement.scrollbar_rect = Rect::new(sb_x, item_area.y, 1, item_area.height);
    }
    let rendered_items = render_dropdown_items(item_area, sb_x, view, theme, hit_map, buf);

    let mut fy = cur_y.saturating_add(rendered_items);
    let max_fy = rect.bottom().saturating_sub(1);
    for (line, is_error) in wrapped_footer.iter().take(usize::from(visible_footer_rows)) {
        if fy >= max_fy {
            break;
        }
        let style = if *is_error {
            theme.danger()
        } else {
            theme.muted()
        };
        let clipped = truncate_to_width(line, usize::from(text_w_u16));
        buf.set_stringn(inner_x, fy, &clipped, usize::from(text_w_u16), style);
        fy = fy.saturating_add(1);
    }

    placement
}

/// Renders a single-line loading spinner box in the dropdown position (`setpop-plan` 3.3).
pub(crate) fn render_loading_dropdown(
    bounds: Rect,
    anchor_row_y: u16,
    preferred_x: u16,
    label: &str,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) -> Rect {
    let desired_w = (display_width(label).saturating_add(6) as u16)
        .max(16)
        .min(bounds.width);
    let placement = compute_dropdown_rect(bounds, anchor_row_y, preferred_x, desired_w, 3);
    let rect = placement.rect;
    if rect.width < 4 || rect.height < 3 {
        return rect;
    }
    clear_box_area(rect, buf.area.x, buf);
    draw_rounded_box(rect, ctx.theme, buf);
    ctx.hit_map.push(rect, HitTarget::SettingsDropdownFrame);
    render_spinner_line(
        rect.x.saturating_add(2),
        rect.y.saturating_add(1),
        usize::from(rect.width.saturating_sub(4)),
        label,
        ctx.theme,
        ctx.throbber,
        buf,
    );
    rect
}

fn measure_dropdown_width(view: &DropdownView<'_>, max_width: u16) -> u16 {
    let mut content_w = 12usize;
    if let Some(header) = view.header {
        let hw = display_width(header.prefix)
            .saturating_add(display_width(header.query))
            .saturating_add(if header.right_hint.is_empty() {
                0
            } else {
                2 + display_width(header.right_hint)
            });
        content_w = content_w.max(hw);
    }
    if view.items.is_empty() {
        if let Some(empty) = view.empty_text {
            content_w = content_w.max(display_width(empty));
        }
    }
    for (line, _) in view.footer_lines {
        content_w = content_w.max(display_width(line));
    }
    let cap = usize::from(max_width.saturating_sub(4));
    if content_w >= cap {
        return max_width;
    }
    let (mut max_label_w, mut max_detail_w) = (0, None);
    for item in view.items {
        max_label_w = max_label_w.max(display_width(&item.label));
        if !item.detail.is_empty() {
            max_detail_w = Some(max_detail_w.unwrap_or(0).max(display_width(&item.detail)));
        }
        content_w = content_w.max(max_label_w + max_detail_w.map_or(0, |d| 3 + d));
        if content_w >= cap {
            return max_width;
        }
    }
    let total = content_w.saturating_add(4); // 2 border + 2 horizontal pad/scrollbar
    total.min(usize::from(max_width)) as u16
}

fn wrap_footer_lines(footer_lines: &[(String, bool)], max_w: usize) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let w = max_w.max(1);
    for (text, is_error) in footer_lines {
        for line in wrap_text(text, w) {
            out.push((line, *is_error));
        }
    }
    out
}

fn render_dropdown_header(
    x: u16,
    y: u16,
    width: usize,
    header: DropdownHeader<'_>,
    theme: Theme,
    buf: &mut Buffer,
) {
    let muted = theme.muted();
    let primary_bold = theme.primary_bold();
    let prefix = truncate_to_width(header.prefix, width);
    let prefix_w = display_width(&prefix);
    buf.set_stringn(x, y, &prefix, prefix_w, muted);
    let rem = width.saturating_sub(prefix_w);
    let query = truncate_to_width(header.query, rem);
    let query_w = display_width(&query);
    if query_w > 0 {
        buf.set_stringn(
            x.saturating_add(prefix_w as u16),
            y,
            &query,
            query_w,
            primary_bold,
        );
    }
    let left_w = prefix_w.saturating_add(query_w);
    let right_w = display_width(header.right_hint);
    if right_w > 0 && left_w.saturating_add(2).saturating_add(right_w) <= width {
        let rx = x.saturating_add(width.saturating_sub(right_w) as u16);
        buf.set_stringn(rx, y, header.right_hint, right_w, muted);
    }
}

fn render_dropdown_items(
    item_area: Rect,
    sb_x: u16,
    view: &DropdownView<'_>,
    theme: Theme,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) -> u16 {
    let width = usize::from(item_area.width);
    let list_h = usize::from(item_area.height);
    if width == 0 || list_h == 0 {
        return 0;
    }

    let total = view.items.len();
    if total == 0 {
        if let Some(empty) = view.empty_text {
            let clipped = truncate_to_width(empty, width);
            buf.set_stringn(item_area.x, item_area.y, &clipped, width, theme.muted());
            return 1;
        }
        return 0;
    }

    let max_scroll = total.saturating_sub(list_h);
    let mut scroll_top = view.scroll_top.min(max_scroll);
    if let Some(sel) = view.selected {
        if sel < scroll_top {
            scroll_top = sel;
        } else if sel >= scroll_top.saturating_add(list_h) {
            scroll_top = sel.saturating_add(1).saturating_sub(list_h);
        }
        scroll_top = scroll_top.min(max_scroll);
    }
    let visible = &view.items[scroll_top..total.min(scroll_top.saturating_add(list_h))];
    let max_label_w = visible
        .iter()
        .map(|it| display_width(&it.label))
        .max()
        .unwrap_or(0)
        .min(width.saturating_sub(4).max(1));

    let sel_bg = theme.selected();
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    for (row_offset, item) in visible.iter().enumerate() {
        let idx = scroll_top + row_offset;
        let y = item_area.y.saturating_add(row_offset as u16);
        let is_selected = item.enabled && view.selected == Some(idx);

        if is_selected {
            for dx in 0..item_area.width {
                buf[(item_area.x.saturating_add(dx), y)].set_style(sel_bg);
            }
        }

        let label_style: Style = if !item.enabled {
            muted
        } else if is_selected {
            primary_bold.patch(sel_bg)
        } else {
            body
        };
        let detail_style: Style = if is_selected {
            muted.patch(sel_bg)
        } else {
            muted
        };

        let clipped_label = truncate_to_width(&item.label, width);
        let label_w = display_width(&clipped_label);
        buf.set_stringn(item_area.x, y, &clipped_label, label_w, label_style);

        if !item.detail.is_empty() {
            let detail_start = max_label_w.max(label_w).saturating_add(3);
            if detail_start < width {
                let rem = width.saturating_sub(detail_start);
                let clipped_detail = truncate_to_width(&item.detail, rem);
                let detail_w = display_width(&clipped_detail);
                buf.set_stringn(
                    item_area.x.saturating_add(detail_start as u16),
                    y,
                    &clipped_detail,
                    detail_w,
                    detail_style,
                );
            }
        }

        hit_map.push(
            Rect::new(item_area.x, y, item_area.width, 1),
            HitTarget::PickerRow(idx),
        );
    }

    if total > list_h {
        let sb_rect = Rect::new(sb_x, item_area.y, 1, item_area.height);
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(list_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(theme.rule());
        StatefulWidget::render(scrollbar, sb_rect, buf, &mut sb_state);
        hit_map.push(sb_rect, HitTarget::Scrollbar(ScrollTarget::SettingsList));
    }

    visible.len() as u16
}

// ---- Simple Settings dropdown state (Provider, CaptionLocale, TargetLang, Live notes) ----

/// Which Settings row owns a [`SettingsDropdownState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsDropdownKind {
    /// API provider list (`ALL_PROVIDERS`).
    Provider,
    /// Installed Windows Live Captions speech recognition locales.
    CaptionLocale {
        /// Installed locales corresponding 1:1 with `items`.
        locales: Vec<CaptionLocale>,
        /// Locale active when the dropdown opened.
        original: Option<CaptionLocale>,
    },
    /// Translation target languages (`Lang::ALL`).
    TargetLang {
        /// Target language active when the dropdown opened.
        original: Lang,
    },
    /// Microphone speech translation toggle (`On` / `Off`, `langfix-plan` LF-U3).
    TranslateMe {
        /// Whether translating user speech was enabled when the dropdown opened.
        original: bool,
    },
    /// Automatic live keynotes toggle (`On` / `Off`).
    LiveNotes {
        /// Whether live notes were enabled when the dropdown opened.
        original: bool,
    },
}

/// Outcome returned by [`SettingsDropdownState::perform_action`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsDropdownAction {
    /// No external side effect required.
    None,
    /// User pressed `Esc` to close only the dropdown.
    Cancel,
    /// User chose an API provider (continues into `KeyInput` with this provider pre-selected).
    SelectProvider(Provider),
    /// User chose a caption recognition locale (only emitted when changed).
    SelectCaptionLocale(CaptionLocale),
    /// User chose a translation target language (only emitted when changed).
    SelectTargetLang(Lang),
    /// User chose Translate my speech On/Off (only emitted when changed).
    SelectTranslateMe(bool),
    /// User chose Live notes On/Off (only emitted when changed).
    SelectLiveNotes(bool),
    /// User confirmed the already-active value (close dropdown without backend command).
    ConfirmUnchanged,
}

/// Pure state for Settings rows that select from a static or language list via dropdown
/// (`setpop-plan` 3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsDropdownState {
    kind: SettingsDropdownKind,
    items: Vec<DropdownItem>,
    footer_lines: Vec<(String, bool)>,
    selected: Option<usize>,
    scroll_top: usize,
    viewport_height: usize,
    scroll_pinned: bool,
}

impl SettingsDropdownState {
    /// Builds the `Provider` dropdown pre-selecting `current`.
    #[must_use]
    pub fn provider(current: Provider) -> Self {
        let items: Vec<DropdownItem> = ALL_PROVIDERS
            .iter()
            .map(|p| DropdownItem::enabled(p.label()))
            .collect();
        let selected = ALL_PROVIDERS.iter().position(|&p| p == current).or(Some(0));
        Self {
            kind: SettingsDropdownKind::Provider,
            items,
            footer_lines: Vec::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
        }
    }

    /// Builds the `Caption language` dropdown from installed Windows speech packs.
    #[must_use]
    pub fn caption_locale(languages: &LanguageStatus, current: Option<CaptionLocale>) -> Self {
        let mut locales = languages.installed.clone();
        if locales.is_empty() {
            if let Some(loc) = current {
                locales.push(loc);
            }
        }
        let items: Vec<DropdownItem> = locales
            .iter()
            .map(|loc| DropdownItem::enabled(loc.label()))
            .collect();
        let selected = current
            .and_then(|c| locales.iter().position(|&loc| loc == c))
            .or_else(|| (!items.is_empty()).then_some(0));
        let footer_lines = if languages.installed.len() <= 1 {
            vec![(SPEECH_PACK_NOTE.to_string(), false)]
        } else {
            Vec::new()
        };
        let original = match &languages.caption {
            CaptionLocaleState::Set(loc) => Some(*loc),
            CaptionLocaleState::Applying { to } => Some(*to),
            CaptionLocaleState::Unknown
            | CaptionLocaleState::NeedsRestart { .. }
            | CaptionLocaleState::Failed { .. } => None,
        };
        Self {
            kind: SettingsDropdownKind::CaptionLocale { locales, original },
            items,
            footer_lines,
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
        }
    }

    /// Builds the `Translate to` dropdown containing all [`Lang::ALL`] languages.
    #[must_use]
    pub fn target_lang(current: Lang) -> Self {
        let items: Vec<DropdownItem> = Lang::ALL
            .iter()
            .map(|lang| DropdownItem::enabled(lang.label()))
            .collect();
        let selected = Lang::ALL.iter().position(|&l| l == current).or(Some(0));
        Self {
            kind: SettingsDropdownKind::TargetLang { original: current },
            items,
            footer_lines: Vec::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
        }
    }

    /// Builds the `Translate my speech` (`On` / `Off`) dropdown (`langfix-plan` LF-U3).
    #[must_use]
    pub fn translate_me(current: bool) -> Self {
        let items = vec![DropdownItem::enabled("On"), DropdownItem::enabled("Off")];
        let selected = Some(if current { 0 } else { 1 });
        Self {
            kind: SettingsDropdownKind::TranslateMe { original: current },
            items,
            footer_lines: Vec::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
        }
    }

    /// Builds the `Live notes` (`On` / `Off`) dropdown.
    #[must_use]
    pub fn live_notes(current: bool) -> Self {
        let items = vec![DropdownItem::enabled("On"), DropdownItem::enabled("Off")];
        let selected = Some(if current { 0 } else { 1 });
        Self {
            kind: SettingsDropdownKind::LiveNotes { original: current },
            items,
            footer_lines: Vec::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scroll_pinned: false,
        }
    }

    /// Returns the pre-built dropdown items.
    #[must_use]
    pub fn items(&self) -> &[DropdownItem] {
        &self.items
    }

    /// Returns the pre-built footer lines `(text, is_error)`.
    #[must_use]
    pub fn footer_lines(&self) -> &[(String, bool)] {
        &self.footer_lines
    }

    /// Returns the currently highlighted index, if any.
    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the current vertical scroll offset.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// Returns `true` when the last scrollbar drag landed on a page with no enabled option.
    pub(crate) fn is_scroll_pinned(&self) -> bool {
        self.scroll_pinned
    }

    /// Moves `scroll_top` to `target_top` from a scrollbar drag and keeps `selected` on an enabled
    /// row inside the visible window when possible (`sbdrag-plan` SB-2, SB-7).
    pub(crate) fn scroll_to_top(&mut self, target_top: usize, viewport_height: usize) -> bool {
        let total = self.items.len();
        if viewport_height == 0 || total <= viewport_height {
            return false;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        let next_top = target_top.min(max_scroll);
        let prev_top = self.scroll_top;
        let prev_sel = self.selected;
        self.scroll_top = next_top;
        let win_end = next_top.saturating_add(viewport_height).min(total);
        if let Some(sel) = self.selected {
            if sel < next_top {
                if let Some(idx) = (next_top..win_end).find(|&i| self.items[i].enabled) {
                    self.selected = Some(idx);
                    self.scroll_pinned = false;
                } else {
                    self.scroll_pinned = true;
                }
            } else if sel >= win_end {
                if let Some(idx) = (next_top..win_end).rev().find(|&i| self.items[i].enabled) {
                    self.selected = Some(idx);
                    self.scroll_pinned = false;
                } else {
                    self.scroll_pinned = true;
                }
            } else {
                self.scroll_pinned = false;
            }
        } else {
            self.scroll_pinned = false;
        }
        self.scroll_top != prev_top || self.selected != prev_sel
    }

    /// Selects row `index` if within bounds and enabled.
    pub fn select_row(&mut self, index: usize) -> bool {
        if !self.items.get(index).is_some_and(|it| it.enabled) {
            return false;
        }
        self.scroll_pinned = false;
        if self.selected == Some(index) {
            return false;
        }
        self.selected = Some(index);
        true
    }

    /// Synchronizes `scroll_top` so `selected` stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize) -> usize {
        self.viewport_height = viewport_height;
        let total = self.items.len();
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if !self.scroll_pinned {
            if let Some(sel) = self.selected {
                if sel < self.scroll_top {
                    self.scroll_top = sel;
                } else if sel >= self.scroll_top.saturating_add(viewport_height) {
                    self.scroll_top = sel.saturating_add(1).saturating_sub(viewport_height);
                }
            }
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on this dropdown.
    pub(crate) fn perform_action(
        &mut self,
        action: SettingsAction,
    ) -> (bool, SettingsDropdownAction) {
        if action == SettingsAction::Cancel {
            return (true, SettingsDropdownAction::Cancel);
        }
        self.scroll_pinned = false;

        let enabled: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| it.enabled.then_some(i))
            .collect();
        if enabled.is_empty() {
            return (false, SettingsDropdownAction::None);
        }
        let cur_pos = self
            .selected
            .and_then(|sel| enabled.iter().position(|&idx| idx == sel))
            .unwrap_or(0);

        match action {
            SettingsAction::MoveUp => {
                if cur_pos == 0 {
                    return (false, SettingsDropdownAction::None);
                }
                self.selected = Some(enabled[cur_pos - 1]);
                (true, SettingsDropdownAction::None)
            }
            SettingsAction::MoveDown => {
                if cur_pos + 1 >= enabled.len() {
                    return (false, SettingsDropdownAction::None);
                }
                self.selected = Some(enabled[cur_pos + 1]);
                (true, SettingsDropdownAction::None)
            }
            SettingsAction::PageUp => {
                if cur_pos == 0 {
                    return (false, SettingsDropdownAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = Some(enabled[cur_pos.saturating_sub(step)]);
                (true, SettingsDropdownAction::None)
            }
            SettingsAction::PageDown => {
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next = cur_pos.saturating_add(step).min(enabled.len() - 1);
                let changed = next != cur_pos;
                self.selected = Some(enabled[next]);
                (changed, SettingsDropdownAction::None)
            }
            SettingsAction::First => {
                if cur_pos == 0 {
                    return (false, SettingsDropdownAction::None);
                }
                self.selected = Some(enabled[0]);
                (true, SettingsDropdownAction::None)
            }
            SettingsAction::Last => {
                let last = enabled.len() - 1;
                if cur_pos == last {
                    return (false, SettingsDropdownAction::None);
                }
                self.selected = Some(enabled[last]);
                (true, SettingsDropdownAction::None)
            }
            SettingsAction::Confirm => self.confirm_selected(),
            _ => (false, SettingsDropdownAction::None),
        }
    }

    fn confirm_selected(&self) -> (bool, SettingsDropdownAction) {
        let Some(idx) = self.selected else {
            return (false, SettingsDropdownAction::None);
        };
        if !self.items.get(idx).is_some_and(|it| it.enabled) {
            return (false, SettingsDropdownAction::None);
        }
        let outcome = match &self.kind {
            SettingsDropdownKind::Provider => ALL_PROVIDERS.get(idx).copied().map_or(
                SettingsDropdownAction::None,
                SettingsDropdownAction::SelectProvider,
            ),
            SettingsDropdownKind::CaptionLocale { locales, original } => {
                match locales.get(idx).copied() {
                    Some(loc) if *original != Some(loc) => {
                        SettingsDropdownAction::SelectCaptionLocale(loc)
                    }
                    Some(_) => SettingsDropdownAction::ConfirmUnchanged,
                    None => SettingsDropdownAction::None,
                }
            }
            SettingsDropdownKind::TargetLang { original } => match Lang::ALL.get(idx).copied() {
                Some(lang) if lang != *original => SettingsDropdownAction::SelectTargetLang(lang),
                Some(_) => SettingsDropdownAction::ConfirmUnchanged,
                None => SettingsDropdownAction::None,
            },
            SettingsDropdownKind::TranslateMe { original } => {
                let chosen = idx == 0;
                if chosen != *original {
                    SettingsDropdownAction::SelectTranslateMe(chosen)
                } else {
                    SettingsDropdownAction::ConfirmUnchanged
                }
            }
            SettingsDropdownKind::LiveNotes { original } => {
                let chosen = idx == 0;
                if chosen != *original {
                    SettingsDropdownAction::SelectLiveNotes(chosen)
                } else {
                    SettingsDropdownAction::ConfirmUnchanged
                }
            }
        };
        (outcome != SettingsDropdownAction::None, outcome)
    }
}
