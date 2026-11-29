//! Model picker state machine and renderer (`onboard-plan` U-3).

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use rtt_core::{ModelInfo, ModelPurpose, Price};
use rtt_session_core::{SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate};
use throbber_widgets_tui::ThrobberState;

use crate::chrome::ctx::RenderCtx;
use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::hit::{HitMap, HitTarget, ScrollTarget};
use crate::keymap::{self, Action, KeyContext};
use crate::screens::settings::dropdown::DropdownItem;
use crate::screens::settings::keys::SettingsAction;
use crate::screens::settings::render::{
    render_settings_subview_hints, render_spinner_line, StyledSpanLine,
};
use crate::screens::settings::SAME_AS_TRANSLATION_LABEL;
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width};

/// Side effect returned by [`ModelPickerState::handle_key`].
#[derive(Debug, Clone, PartialEq)]
pub enum ModelPickerAction {
    /// No backend command needed.
    None,
    /// Send a [`SettingsCommand`] (e.g. `Choose`).
    Send(SettingsCommand),
    /// User pressed `Esc` to close the picker.
    Cancel,
}

/// Outcome returned by [`ModelPickerState::apply_settings_update`].
#[derive(Debug, Clone, PartialEq)]
pub enum ModelPickerUpdateResult {
    /// No follow-up command needed.
    None,
    /// Send a chained [`SettingsCommand`] (e.g. second probe `Reply` or `Apply`).
    SendNext(SettingsCommand),
    /// Model selection was persisted and applied.
    Applied(SettingsStatus),
}

/// Pure state for the U-3 filterable, scrollable model list with inline probe status.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPickerState {
    pub(crate) purpose: ModelPurpose,
    probe_both_then_apply: bool,
    include_same_as_translation: bool,
    chat: Vec<ModelInfo>,
    speech_count: usize,
    filter: String,
    filter_display: String,
    dropdown_items: Vec<DropdownItem>,
    dropdown_footer: Vec<(String, bool)>,
    selected: usize,
    scroll_top: usize,
    viewport_height: usize,
    scrollbar_rect: Rect,
    probing: Option<(ModelPurpose, String)>,
    last_probed: Option<(String, u64)>,
    applying: bool,
    error: Option<String>,
}

impl ModelPickerState {
    /// Creates a new model picker from a [`SettingsUpdate::Models`] payload.
    #[must_use]
    pub fn new(
        purpose: ModelPurpose,
        probe_both_then_apply: bool,
        chat: Vec<ModelInfo>,
        speech_count: usize,
        initial_model: Option<&str>,
    ) -> Self {
        let include_same_as_translation = purpose == ModelPurpose::Notes;
        let selected = if include_same_as_translation {
            match initial_model.map(str::trim) {
                None | Some("") => 0,
                Some(target) => chat
                    .iter()
                    .position(|m| m.id == target)
                    .map_or(0, |pos| pos + 1),
            }
        } else {
            initial_model
                .and_then(|target| chat.iter().position(|m| m.id == target))
                .or_else(|| chat.iter().position(|m| m.suggested))
                .unwrap_or(0)
        };
        let mut picker = Self {
            purpose,
            probe_both_then_apply,
            include_same_as_translation,
            chat,
            speech_count,
            filter: String::new(),
            filter_display: "_".to_string(),
            dropdown_items: Vec::new(),
            dropdown_footer: Vec::new(),
            selected,
            scroll_top: 0,
            viewport_height: 0,
            scrollbar_rect: Rect::default(),
            probing: None,
            last_probed: None,
            applying: false,
            error: None,
        };
        picker.rebuild_dropdown_cache();
        picker
    }

    /// Rebuilds cached dropdown items and footer lines whenever filter, probing, or error changes.
    fn rebuild_dropdown_cache(&mut self) {
        self.filter_display = format!("{}_", self.filter);
        self.dropdown_items.clear();
        if self.has_same_as_translation_row() {
            self.dropdown_items
                .push(DropdownItem::enabled(SAME_AS_TRANSLATION_LABEL));
        }
        let needle = self.filter.to_ascii_lowercase();
        for m in &self.chat {
            if !needle.is_empty() && !m.id.to_ascii_lowercase().contains(&needle) {
                continue;
            }
            let is_probing = self
                .probing
                .as_ref()
                .is_some_and(|(_, id)| id.as_str() == m.id.as_str());
            let detail = if is_probing {
                "Testing…".to_string()
            } else {
                let mut parts: Vec<String> = Vec::new();
                if m.suggested {
                    parts.push("Default".to_string());
                }
                if let Some(p) = m.price {
                    parts.push(format_model_price(&p));
                }
                if let Some((ref probed_id, ms)) = self.last_probed {
                    if probed_id == &m.id {
                        parts.push(format_probe_seconds(ms));
                    }
                }
                parts.join("   ")
            };
            self.dropdown_items
                .push(DropdownItem::with_detail(m.id.clone(), detail, true));
        }

        self.dropdown_footer.clear();
        if let Some(ref err) = self.error {
            self.dropdown_footer.push((err.clone(), true));
        }
        let chat_n = self.chat.len();
        let chat_word = if chat_n == 1 {
            "chat model"
        } else {
            "chat models"
        };
        let summary = if self.speech_count > 0 {
            let speech_word = if self.speech_count == 1 {
                "speech-to-text model"
            } else {
                "speech-to-text models"
            };
            format!(
                "{chat_n} {chat_word} · {} {speech_word} (for future use)",
                self.speech_count
            )
        } else {
            format!("{chat_n} {chat_word}")
        };
        self.dropdown_footer.push((summary, false));
    }

    /// Returns the pre-built dropdown items (zero per-frame allocations).
    #[must_use]
    pub(crate) fn dropdown_items(&self) -> &[DropdownItem] {
        &self.dropdown_items
    }

    /// Returns the pre-built dropdown footer lines `(text, is_error)`.
    #[must_use]
    pub(crate) fn dropdown_footer(&self) -> &[(String, bool)] {
        &self.dropdown_footer
    }

    /// Returns the cached `"<filter>_"` header query text.
    #[must_use]
    pub(crate) fn filter_display(&self) -> &str {
        &self.filter_display
    }

    /// Returns the header prefix for dropdown mode (`"<purpose>  "`).
    #[must_use]
    pub(crate) const fn dropdown_header_prefix(&self) -> &'static str {
        match self.purpose {
            ModelPurpose::Translate => "Translation model  ",
            ModelPurpose::Reply => "Reply model  ",
            ModelPurpose::Notes => "Notes model  ",
        }
    }

    /// Returns the current vertical scroll offset.
    /// Returns the topmost visible row index in the model picker list.
    #[must_use]
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// Returns the model purpose (`Translate` or `Reply`).
    #[must_use]
    pub fn purpose(&self) -> ModelPurpose {
        self.purpose
    }

    /// Returns whether this picker probes both `Translate` and `Reply` before applying.
    #[must_use]
    pub fn probe_both_then_apply(&self) -> bool {
        self.probe_both_then_apply
    }

    /// Returns the English label for this picker's purpose.
    #[must_use]
    pub const fn purpose_label(&self) -> &'static str {
        match self.purpose {
            ModelPurpose::Translate => "Translation model",
            ModelPurpose::Reply => "Reply model",
            ModelPurpose::Notes => "Notes model",
        }
    }

    /// Returns the current filter query string.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Returns the currently highlighted index within [`Self::filtered_models`].
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    fn clear_error(&mut self) {
        if self.error.take().is_some() {
            self.rebuild_dropdown_cache();
        }
    }

    /// Selects filtered row `index` when not busy and within bounds (`liveui-plan` 4.1).
    ///
    /// Returns `true` when the highlighted row changed.
    pub fn select_row(&mut self, index: usize) -> bool {
        if self.is_busy() || index >= self.total_filtered_rows() || self.selected == index {
            return false;
        }
        self.selected = index;
        self.clear_error();
        true
    }

    /// Returns the total chat model count before filtering.
    #[must_use]
    pub fn total_chat_count(&self) -> usize {
        self.chat.len()
    }

    /// Returns the speech model count returned by the provider.
    #[must_use]
    pub fn speech_count(&self) -> usize {
        self.speech_count
    }

    /// Returns `true` while a probe or apply command is in flight.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.probing.is_some() || self.applying
    }

    /// Returns the currently probing `(purpose, model_id)`, if any.
    #[must_use]
    pub fn probing(&self) -> Option<(ModelPurpose, &str)> {
        self.probing.as_ref().map(|(p, m)| (*p, m.as_str()))
    }

    /// Returns the last successfully probed `(model_id, latency_ms)`, if any.
    #[must_use]
    pub fn last_probed(&self) -> Option<(&str, u64)> {
        self.last_probed.as_ref().map(|(m, ms)| (m.as_str(), *ms))
    }

    /// Returns the latest probe/apply error message, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Returns `true` when the `"Same as translation"` row is currently visible at index 0.
    #[must_use]
    pub fn has_same_as_translation_row(&self) -> bool {
        if !self.include_same_as_translation {
            return false;
        }
        if self.filter.is_empty() {
            return true;
        }
        SAME_AS_TRANSLATION_LABEL
            .to_ascii_lowercase()
            .contains(&self.filter.to_ascii_lowercase())
    }

    /// Returns `true` when the `"Same as translation"` option is currently highlighted.
    #[must_use]
    pub fn is_same_as_translation_selected(&self) -> bool {
        self.has_same_as_translation_row() && self.selected == 0
    }

    /// Returns total visible selectable rows (including `"Same as translation"` when shown).
    #[must_use]
    pub fn total_filtered_rows(&self) -> usize {
        usize::from(self.has_same_as_translation_row()) + self.filtered_models().len()
    }

    /// Returns chat models matching `self.filter` (case-insensitive substring match, U-3).
    #[must_use]
    pub fn filtered_models(&self) -> Vec<&ModelInfo> {
        if self.filter.is_empty() {
            return self.chat.iter().collect();
        }
        let needle = self.filter.to_ascii_lowercase();
        self.chat
            .iter()
            .filter(|m| m.id.to_ascii_lowercase().contains(&needle))
            .collect()
    }

    /// Returns the currently highlighted model, if a concrete model is selected.
    #[must_use]
    pub fn selected_model(&self) -> Option<&ModelInfo> {
        let filtered = self.filtered_models();
        if self.has_same_as_translation_row() {
            if self.selected == 0 {
                None
            } else {
                filtered.get(self.selected - 1).copied()
            }
        } else {
            filtered.get(self.selected).copied()
        }
    }

    /// Returns the last rendered full-view scrollbar rectangle (used when post-key full-popup
    /// model picker is active).
    #[must_use]
    pub(crate) fn scrollbar_rect(&self) -> Rect {
        self.scrollbar_rect
    }

    /// Moves `scroll_top` to `target_top` from a scrollbar drag and keeps `selected` inside the
    /// visible window (`sbdrag-plan` SB-2, SB-7).
    pub(crate) fn scroll_to_top(&mut self, target_top: usize, viewport_height: usize) -> bool {
        if self.is_busy() {
            return false;
        }
        let total = self.total_filtered_rows();
        if viewport_height == 0 || total <= viewport_height {
            return false;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        let next_top = target_top.min(max_scroll);
        let prev_top = self.scroll_top;
        let prev_sel = self.selected;
        self.scroll_top = next_top;
        if self.selected < next_top {
            self.selected = next_top;
        } else if self.selected >= next_top.saturating_add(viewport_height) {
            self.selected = next_top
                .saturating_add(viewport_height)
                .saturating_sub(1)
                .min(total - 1);
        }
        self.scroll_top != prev_top || self.selected != prev_sel
    }

    /// Synchronizes scroll offset so `self.selected` stays inside `viewport_height`.
    pub fn sync_scroll(&mut self, viewport_height: usize, total: usize) -> usize {
        self.viewport_height = viewport_height;
        if viewport_height == 0 || total == 0 {
            self.scroll_top = 0;
            return 0;
        }
        if self.selected >= total {
            self.selected = total - 1;
        }
        let max_scroll = total.saturating_sub(viewport_height);
        if self.selected < self.scroll_top {
            self.scroll_top = self.selected;
        } else if self.selected >= self.scroll_top.saturating_add(viewport_height) {
            self.scroll_top = self
                .selected
                .saturating_add(1)
                .saturating_sub(viewport_height);
        }
        self.scroll_top = self.scroll_top.min(max_scroll);
        self.scroll_top
    }

    /// Appends pasted non-control text into the filter query.
    pub fn handle_paste(&mut self, text: &str) -> bool {
        if self.is_busy() {
            return false;
        }
        let cleaned: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if cleaned.is_empty() {
            return false;
        }
        self.filter.push_str(&cleaned);
        self.selected = 0;
        self.scroll_top = 0;
        self.error = None;
        self.rebuild_dropdown_cache();
        true
    }

    /// Handles a key press inside the model picker (U-3).
    pub fn handle_key(&mut self, key: KeyEvent) -> (bool, ModelPickerAction) {
        if let Some(binding) = keymap::lookup(KeyContext::SettingsModelPicker, &key) {
            if let Action::Settings(action) = binding.action {
                return self.perform_action(action);
            }
        }
        self.handle_char_key(key)
    }

    /// Executes a keymap-dispatched [`SettingsAction`] on the model picker state.
    pub(crate) fn perform_action(&mut self, action: SettingsAction) -> (bool, ModelPickerAction) {
        if action == SettingsAction::Cancel {
            self.probing = None;
            self.applying = false;
            return (true, ModelPickerAction::Cancel);
        }
        if self.is_busy() {
            return (false, ModelPickerAction::None);
        }

        if action == SettingsAction::ClearInput {
            if self.filter.is_empty() {
                return (false, ModelPickerAction::None);
            }
            self.filter.clear();
            self.selected = 0;
            self.scroll_top = 0;
            self.error = None;
            self.rebuild_dropdown_cache();
            return (true, ModelPickerAction::None);
        }

        let filtered_len = self.total_filtered_rows();

        match action {
            SettingsAction::MoveUp => {
                if filtered_len == 0 || self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                self.selected -= 1;
                self.clear_error();
                (true, ModelPickerAction::None)
            }
            SettingsAction::MoveDown => {
                if filtered_len == 0 || self.selected + 1 >= filtered_len {
                    return (false, ModelPickerAction::None);
                }
                self.selected += 1;
                self.clear_error();
                (true, ModelPickerAction::None)
            }
            SettingsAction::PageUp => {
                if filtered_len == 0 || self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                self.selected = self.selected.saturating_sub(step);
                self.clear_error();
                (true, ModelPickerAction::None)
            }
            SettingsAction::PageDown => {
                if filtered_len == 0 {
                    return (false, ModelPickerAction::None);
                }
                let step = self.viewport_height.saturating_sub(1).max(1);
                let next = self.selected.saturating_add(step).min(filtered_len - 1);
                let changed = next != self.selected;
                self.selected = next;
                if changed {
                    self.clear_error();
                }
                (changed, ModelPickerAction::None)
            }
            SettingsAction::First => {
                if self.selected == 0 {
                    return (false, ModelPickerAction::None);
                }
                self.selected = 0;
                self.clear_error();
                (true, ModelPickerAction::None)
            }
            SettingsAction::Last => {
                if filtered_len == 0 {
                    return (false, ModelPickerAction::None);
                }
                let last = filtered_len - 1;
                if self.selected == last {
                    return (false, ModelPickerAction::None);
                }
                self.selected = last;
                self.clear_error();
                (true, ModelPickerAction::None)
            }
            SettingsAction::Backspace => {
                let popped = self.filter.pop().is_some();
                if popped {
                    self.selected = 0;
                    self.scroll_top = 0;
                    self.error = None;
                    self.rebuild_dropdown_cache();
                }
                (popped, ModelPickerAction::None)
            }
            SettingsAction::Confirm => {
                if self.is_same_as_translation_selected() {
                    self.probing = None;
                    self.last_probed = None;
                    self.applying = true;
                    self.error = None;
                    self.rebuild_dropdown_cache();
                    return (
                        true,
                        ModelPickerAction::Send(SettingsCommand::Choose {
                            purpose: self.purpose,
                            model: String::new(),
                        }),
                    );
                }
                let Some(model) = self.selected_model() else {
                    return (false, ModelPickerAction::None);
                };
                let model_id = model.id.clone();
                self.probing = Some((self.purpose, model_id.clone()));
                self.last_probed = None;
                self.error = None;
                self.rebuild_dropdown_cache();
                (
                    true,
                    ModelPickerAction::Send(SettingsCommand::Choose {
                        purpose: self.purpose,
                        model: model_id,
                    }),
                )
            }
            _ => (false, ModelPickerAction::None),
        }
    }

    /// Handles free-text filter typing (K-4 fallback outside keymap bindings).
    pub(crate) fn handle_char_key(&mut self, key: KeyEvent) -> (bool, ModelPickerAction) {
        if self.is_busy() {
            return (false, ModelPickerAction::None);
        }
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char(ch) if no_ctrl_alt && !ch.is_control() => {
                self.filter.push(ch);
                self.selected = 0;
                self.scroll_top = 0;
                self.error = None;
                self.rebuild_dropdown_cache();
                (true, ModelPickerAction::None)
            }
            _ => (false, ModelPickerAction::None),
        }
    }

    /// Applies an incoming [`SettingsUpdate`] while this picker is active.
    pub fn apply_settings_update(
        &mut self,
        update: &SettingsUpdate,
    ) -> (bool, ModelPickerUpdateResult) {
        match update {
            SettingsUpdate::Busy(SettingsTask::Probing(purpose)) => {
                if let Some((ref mut cur_p, _)) = self.probing {
                    *cur_p = *purpose;
                }
                (true, ModelPickerUpdateResult::None)
            }
            SettingsUpdate::Busy(SettingsTask::Applying) => {
                self.applying = true;
                (true, ModelPickerUpdateResult::None)
            }
            SettingsUpdate::Probed {
                purpose,
                model,
                latency_ms,
            } => {
                if !model.is_empty() {
                    self.last_probed = Some((model.clone(), *latency_ms));
                } else {
                    self.last_probed = None;
                }
                if self.probe_both_then_apply && *purpose == ModelPurpose::Translate {
                    self.probing = Some((ModelPurpose::Reply, model.clone()));
                    self.rebuild_dropdown_cache();
                    (
                        true,
                        ModelPickerUpdateResult::SendNext(SettingsCommand::Choose {
                            purpose: ModelPurpose::Reply,
                            model: model.clone(),
                        }),
                    )
                } else {
                    self.probing = None;
                    self.applying = true;
                    self.rebuild_dropdown_cache();
                    (
                        true,
                        ModelPickerUpdateResult::SendNext(SettingsCommand::Apply),
                    )
                }
            }
            SettingsUpdate::Applied(status) => {
                self.probing = None;
                self.applying = false;
                self.error = None;
                self.rebuild_dropdown_cache();
                (true, ModelPickerUpdateResult::Applied(status.clone()))
            }
            SettingsUpdate::Failed {
                task: SettingsTask::Probing(_) | SettingsTask::Applying,
                reason,
            } => {
                self.probing = None;
                self.applying = false;
                self.error = Some(reason.clone());
                self.rebuild_dropdown_cache();
                (true, ModelPickerUpdateResult::None)
            }
            _ => (false, ModelPickerUpdateResult::None),
        }
    }
}

/// Formats model token pricing in USD per 1M tokens (`"$0.75 / $4.50"`, U-3).
#[must_use]
pub fn format_model_price(price: &Price) -> String {
    format!("${:.2} / ${:.2}", price.input, price.output)
}

/// Formats a model probe duration as `"Test 0.8s"` (U-3, U-4).
#[must_use]
pub fn format_probe_seconds(latency_ms: u64) -> String {
    format!("Test {:.1}s", (latency_ms as f64) / 1_000.0)
}

/// Renders the U-3 model picker into `area`, with optional vertical scrollbar in `sb_area`.
///
/// When `show_bottom_hints` is `true`, renders the U-3 key hint line directly below the summary
/// line (used in the Settings tab inline expansion; first-run renders hints on the screen footer).
// Thin public adapter preserving the `lib.rs` P-1 signature (internal callers use `render_model_picker_with_ctx`).
#[allow(clippy::too_many_arguments)]
pub fn render_model_picker(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ModelPickerState,
    show_bottom_hints: bool,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    let mut ctx = RenderCtx {
        theme,
        hit_map,
        throbber: throbber_state,
        now: Instant::now(),
    };
    render_model_picker_with_ctx(area, sb_area, picker, show_bottom_hints, &mut ctx, buf);
}

enum PickerEntry {
    SameAsTranslation,
    Model(String, bool, Option<Price>),
}

/// Renders the U-3 model picker using [`RenderCtx`] (`screens-plan` 4.3 R-1).
pub(crate) fn render_model_picker_with_ctx(
    area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ModelPickerState,
    show_bottom_hints: bool,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    render_model_picker_header(area, picker, ctx.theme, buf);

    let rem_after_header = area.height.saturating_sub(1);
    if rem_after_header == 0 {
        return;
    }

    // Reserve footer rows at the bottom of the picker block: error (0..1) + summary (1) + hints (0..1).
    let error_rows = u16::from(picker.error().is_some());
    let hint_rows = u16::from(show_bottom_hints);
    let reserved = error_rows.saturating_add(1).saturating_add(hint_rows);

    let list_h_u16 = rem_after_header.saturating_sub(reserved);
    let list_area = Rect::new(area.x, area.y.saturating_add(1), area.width, list_h_u16);
    let rows_used = render_model_picker_rows(list_area, sb_area, picker, ctx, buf);

    let footer_y = list_area.y.saturating_add(rows_used);
    render_model_picker_footer(area, footer_y, picker, show_bottom_hints, ctx, buf);
}

fn render_model_picker_header(
    area: Rect,
    picker: &ModelPickerState,
    theme: Theme,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    let primary_bold = theme.primary_bold();
    let muted = theme.muted();

    // Row 0: "<purpose>  <filter>_                 Type to filter"
    let label = picker.purpose_label();
    let left_prefix = format!("{label}  ");
    let filter_disp = format!("{}_", picker.filter());
    let left_w = display_width(&left_prefix).saturating_add(display_width(&filter_disp));
    let right_hint = "Type to filter";
    let right_w = display_width(right_hint);

    let left_spans: StyledSpanLine = vec![(left_prefix, muted), (filter_disp, primary_bold)];
    render_span_line_clipped(area.x, area.y, width, &left_spans, buf);
    if left_w.saturating_add(2).saturating_add(right_w) <= width {
        let rx = area.x.saturating_add(width.saturating_sub(right_w) as u16);
        buf.set_stringn(rx, area.y, right_hint, right_w, muted);
    }
}

fn render_model_picker_rows(
    list_area: Rect,
    sb_area: Option<Rect>,
    picker: &mut ModelPickerState,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) -> u16 {
    let width = usize::from(list_area.width);
    let list_h = usize::from(list_area.height);
    picker.scrollbar_rect = Rect::default();
    let primary_bold = ctx.theme.primary_bold();
    let body = ctx.theme.body();
    let muted = ctx.theme.muted();

    let mut entries: Vec<PickerEntry> = Vec::new();
    if picker.has_same_as_translation_row() {
        entries.push(PickerEntry::SameAsTranslation);
    }
    for m in picker.filtered_models() {
        entries.push(PickerEntry::Model(m.id.clone(), m.suggested, m.price));
    }
    let total = entries.len();
    let scroll_top = picker.sync_scroll(list_h, total);
    let selected = picker.selected();
    let probing_id = picker.probing().map(|(_, m)| m.to_string());
    let last_probed = picker.last_probed().map(|(m, ms)| (m.to_string(), ms));

    if list_h > 0 {
        if total == 0 {
            let empty_msg = truncate_to_width("  No matching models", width);
            buf.set_stringn(list_area.x, list_area.y, &empty_msg, width, muted);
        } else {
            let visible = &entries[scroll_top..total.min(scroll_top.saturating_add(list_h))];
            let max_id_w = visible
                .iter()
                .map(|entry| match entry {
                    PickerEntry::SameAsTranslation => display_width(SAME_AS_TRANSLATION_LABEL),
                    PickerEntry::Model(id, _, _) => display_width(id),
                })
                .max()
                .unwrap_or(12)
                .clamp(16, width.saturating_sub(6).max(16));

            for (row_offset, entry) in visible.iter().enumerate() {
                let idx = scroll_top + row_offset;
                let y = list_area.y.saturating_add(row_offset as u16);
                let id_style = if idx == selected { primary_bold } else { body };

                match entry {
                    PickerEntry::SameAsTranslation => {
                        let spans: StyledSpanLine = vec![
                            ("  ".to_string(), muted),
                            (SAME_AS_TRANSLATION_LABEL.to_string(), id_style),
                        ];
                        render_span_line_clipped(list_area.x, y, width, &spans, buf);
                    }
                    PickerEntry::Model(id, suggested, price) => {
                        let is_probing_this = probing_id.as_deref() == Some(id.as_str());
                        let probed_ms = last_probed
                            .as_ref()
                            .filter(|(m, _)| m == id)
                            .map(|(_, ms)| *ms);
                        let meta = ModelRowMeta {
                            id,
                            suggested: *suggested,
                            price: *price,
                            is_probing: is_probing_this,
                            probed_ms,
                            max_id_w,
                            id_style,
                        };
                        render_model_entry_row_inner(list_area.x, y, width, &meta, ctx, buf);
                    }
                }
                ctx.hit_map.push(
                    Rect::new(list_area.x, y, list_area.width, 1),
                    HitTarget::PickerRow(idx),
                );
            }

            if total > list_h {
                if let Some(sb) = sb_area {
                    let sb_rect = Rect::new(sb.x, list_area.y, 1, list_area.height);
                    let max_scroll = total.saturating_sub(list_h);
                    let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                        .viewport_content_length(list_h)
                        .position(scroll_top.min(max_scroll));
                    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                        .begin_symbol(None)
                        .end_symbol(None)
                        .track_symbol(None)
                        .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
                        .thumb_style(ctx.theme.rule());
                    StatefulWidget::render(scrollbar, sb_rect, buf, &mut sb_state);
                    ctx.hit_map
                        .push(sb_rect, HitTarget::Scrollbar(ScrollTarget::SettingsList));
                    picker.scrollbar_rect = sb_rect;
                }
            }
        }
    }

    if total == 0 {
        1u16.min(list_area.height)
    } else {
        (total.min(list_h)) as u16
    }
}

struct ModelRowMeta<'a> {
    id: &'a str,
    suggested: bool,
    price: Option<Price>,
    is_probing: bool,
    probed_ms: Option<u64>,
    max_id_w: usize,
    id_style: ratatui::style::Style,
}

fn render_model_entry_row_inner(
    x: u16,
    y: u16,
    width: usize,
    meta: &ModelRowMeta<'_>,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let muted = ctx.theme.muted();
    let id_w = display_width(meta.id);
    let pad_after_id = meta.max_id_w.saturating_sub(id_w).saturating_add(4);

    let mut spans: StyledSpanLine = vec![
        ("  ".to_string(), muted),
        (meta.id.to_string(), meta.id_style),
    ];

    let mut meta_parts: Vec<String> = Vec::new();
    if meta.suggested {
        meta_parts.push("Default".to_string());
    }
    if let Some(p) = meta.price {
        meta_parts.push(format_model_price(&p));
    }

    if meta.is_probing {
        let prefix_w = 2usize.saturating_add(id_w);
        render_span_line_clipped(x, y, width, &spans, buf);
        let spin_offset = prefix_w.saturating_add(3);
        if spin_offset < width {
            render_spinner_line(
                x.saturating_add(spin_offset as u16),
                y,
                width.saturating_sub(spin_offset),
                "Testing…",
                ctx.theme,
                ctx.throbber,
                buf,
            );
        }
    } else {
        if let Some(ms) = meta.probed_ms {
            meta_parts.push(format_probe_seconds(ms));
        }
        if !meta_parts.is_empty() {
            spans.push((" ".repeat(pad_after_id), muted));
            spans.push((meta_parts.join("      "), muted));
        }
        render_span_line_clipped(x, y, width, &spans, buf);
    }
}

fn render_model_picker_footer(
    area: Rect,
    mut footer_y: u16,
    picker: &ModelPickerState,
    show_bottom_hints: bool,
    ctx: &mut RenderCtx<'_>,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    let muted = ctx.theme.muted();
    let danger = ctx.theme.danger();
    let max_y = area.y.saturating_add(area.height);

    if let Some(err) = picker.error() {
        if footer_y < max_y {
            let clipped = truncate_to_width(err, width);
            buf.set_stringn(area.x, footer_y, &clipped, width, danger);
            footer_y = footer_y.saturating_add(1);
        }
    }

    if footer_y < max_y {
        let chat_n = picker.total_chat_count();
        let chat_word = if chat_n == 1 {
            "chat model"
        } else {
            "chat models"
        };
        let summary = if picker.speech_count() > 0 {
            let speech_n = picker.speech_count();
            let speech_word = if speech_n == 1 {
                "speech-to-text model"
            } else {
                "speech-to-text models"
            };
            let full = format!("{chat_n} {chat_word} · {speech_n} {speech_word} (for future use)");
            if display_width(&full) <= width {
                full
            } else {
                format!("{chat_n} {chat_word} · {speech_n} {speech_word}")
            }
        } else {
            format!("{chat_n} {chat_word}")
        };
        let clipped = truncate_to_width(&summary, width);
        buf.set_stringn(area.x, footer_y, &clipped, width, muted);
        footer_y = footer_y.saturating_add(1);
    }

    if show_bottom_hints && footer_y < max_y {
        render_settings_subview_hints(
            area.x,
            footer_y,
            width,
            KeyContext::SettingsModelPicker,
            ctx.theme,
            ctx.hit_map,
            buf,
        );
    }
}
