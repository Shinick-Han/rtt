//! Shared Live and Settings reply coach selection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};
use rtt_core::{
    CliAgentKind, CliSessionCandidate, CliSessionPage, CliToolMode, CoachTab, ReplyBackend,
};
use rtt_session_core::{SettingsCommand, SettingsStatus};
use throbber_widgets_tui::{Throbber, ThrobberState, BRAILLE_SIX};
use time::OffsetDateTime;

use crate::hit::{HitMap, HitTarget, MouseInput};
use crate::keymap::{self, Action};
use crate::screens::settings::{keys::SettingsAction, DropdownItem, SettingsSubView};
use crate::state::{TuiAction, TuiState, SPINNER_TICK_INTERVAL};
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width};

const COACH_PAGE_SIZE: usize = 25;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CachedCoachTab {
    sessions: Arc<Vec<CliSessionCandidate>>,
    next_offset: usize,
    total: usize,
    has_more: bool,
    problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CoachRowTarget {
    Api,
    Session(usize),
}

/// Shared picker for the loaded portion of one coach tab.
#[derive(Debug, Clone, PartialEq)]
pub struct CoachPickerState {
    // Settings clones its view every frame, so share the discovery snapshot.
    data: CachedCoachTab,
    visible_targets: Arc<Vec<CoachRowTarget>>,
    tab: CoachTab,
    pending_request: Option<(CoachTab, usize, bool)>,
    pub(crate) filtering: bool,
    filter: String,
    pub(crate) rows: Arc<[DropdownItem]>,
    pub(crate) selected: usize,
    pub(crate) scroll_top: usize,
    viewport: usize,
    pub(crate) loading: bool,
    preferred_tool_mode: CliToolMode,
}

impl CoachPickerState {
    pub(crate) fn new(status: &SettingsStatus, tab: CoachTab) -> Self {
        let preferred_tool_mode = match status.reply_backend {
            ReplyBackend::CliSession {
                agent, tool_mode, ..
            } if agent.supports_tool_mode(CliToolMode::NoTools) => tool_mode,
            _ => CliToolMode::NoTools,
        };
        Self {
            data: CachedCoachTab::default(),
            visible_targets: Arc::default(),
            tab,
            pending_request: None,
            filtering: false,
            filter: String::new(),
            rows: Arc::default(),
            selected: 0,
            scroll_top: 0,
            viewport: 8,
            loading: false,
            preferred_tool_mode,
        }
    }

    fn session(&self, row: usize) -> Option<&CliSessionCandidate> {
        match *self.visible_targets.get(row)? {
            CoachRowTarget::Api => None,
            CoachRowTarget::Session(i) => self.data.sessions.get(i),
        }
    }

    fn effective_tool_mode(&self, row: usize) -> CliToolMode {
        match self.session(row) {
            Some(s) if !s.agent.supports_tool_mode(CliToolMode::NoTools) => {
                s.agent.default_tool_mode()
            }
            _ => self.preferred_tool_mode,
        }
    }

    fn apply_selection(&self) -> ReplyBackend {
        let Some(s) = self.session(self.selected) else {
            return ReplyBackend::Api;
        };
        ReplyBackend::CliSession {
            agent: s.agent,
            session_id: s.session_id.clone(),
            session_path: s.session_path.clone(),
            cwd: s.cwd.clone(),
            label: s.safe_label.clone(),
            tool_mode: self.effective_tool_mode(self.selected),
        }
    }

    pub(crate) fn problems(&self) -> &[String] {
        &self.data.problems
    }

    pub(crate) fn status_line(&self, spinner: &ThrobberState, width: u16) -> String {
        let max_w = usize::from(width);
        let compact = width < 46;
        let spin = self.loading.then(|| {
            Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .to_symbol_span(spinner)
                .content
                .into_owned()
        });
        let progress = format!("{}/{}", self.data.sessions.len(), self.data.total);
        let has_err = !self.data.problems.is_empty();
        if compact && has_err && self.data.sessions.is_empty() && !self.filtering {
            let prefix = match &spin {
                Some(s) => format!("{s} {progress} · "),
                None => format!("{progress} · "),
            };
            let rem = max_w.saturating_sub(display_width(&prefix));
            return format!(
                "{prefix}{}",
                truncate_to_width(&self.data.problems.join(" · "), rem)
            );
        }
        let mode = self.effective_tool_mode(self.selected).label();
        let base_mode = |short: bool| -> String {
            match self.session(self.selected) {
                Some(s) if !s.agent.supports_tool_mode(CliToolMode::NoTools) => {
                    if short {
                        mode.into()
                    } else {
                        format!("{mode} ({})", s.agent.label())
                    }
                }
                Some(_) if compact => mode.into(),
                Some(_) => format!("{mode} · t Toggle"),
                None => "Reply coach".into(),
            }
        };
        let mut core = base_mode(false);
        if !compact && self.session(self.selected).is_some() {
            core.insert_str(0, "Tools: ");
        }
        core.push_str(&format!(" · {progress}"));
        if compact && has_err {
            core.push_str(" · !");
        } else if !self.filtering && !compact {
            core.push_str(" · r Refresh · / Filter");
        }
        let with_spin = |s: String| match &spin {
            Some(sym) if compact => format!("{sym} {s}"),
            Some(sym) => format!("{sym} Loading… · {s}"),
            None => s,
        };
        if !self.filtering {
            let out = with_spin(core);
            return if compact {
                truncate_to_width(&out, max_w)
            } else {
                out
            };
        }
        let full = with_spin(format!("/{}_ · {core}", self.filter));
        if !compact || display_width(&full) <= max_w {
            return full;
        }
        // Compact narrow footer (e.g. 52x16 = 42 cols): keep tool mode + progress (+ error) intact
        // and shrink only the filter display to fit on one line.
        let mut suffix = with_spin(core);
        if display_width(&suffix).saturating_add(7) > max_w {
            let mut short_core = format!("{} · {progress}", base_mode(true));
            if has_err {
                short_core.push_str(" · !");
            }
            suffix = with_spin(short_core);
        }
        let sep = " · ";
        let avail = max_w
            .saturating_sub(display_width(&suffix))
            .saturating_sub(display_width(sep));
        if avail < 2 {
            return truncate_to_width(&suffix, max_w);
        }
        let raw_filter = format!("/{}_", self.filter);
        let filter_disp = truncate_to_width(&raw_filter, avail);
        format!("{filter_disp}{sep}{suffix}")
    }

    pub(crate) fn render_tabs(
        &self,
        area: Rect,
        theme: Theme,
        hits: &mut HitMap,
        buf: &mut Buffer,
    ) {
        let mut x = area.x;
        for tab in CoachTab::ALL {
            if x >= area.right() {
                break;
            }
            let style = if self.tab == tab {
                theme.primary_bold()
            } else {
                theme.muted()
            };
            let (end, _) =
                buf.set_stringn(x, area.y, tab.label(), usize::from(area.right() - x), style);
            hits.push(
                Rect::new(x, area.y, end - x, 1),
                HitTarget::CoachPickerTab(tab),
            );
            x = end.saturating_add(2);
        }
    }

    pub(crate) fn accent_seat(&self, idx: usize, area: Rect, theme: Theme, buf: &mut Buffer) {
        if area.width >= 6
            && self
                .session(idx)
                .is_some_and(|s| s.stackbite_seat.is_some())
        {
            let mut style = theme.primary_bold();
            if idx == self.selected {
                style = style.patch(theme.selected());
            }
            buf.set_style(Rect::new(area.x + 2, area.y, 4, 1), style);
        }
    }

    pub(crate) fn sync_scroll(&mut self, height: usize) {
        self.viewport = height.max(1);
        self.scroll_top = self
            .scroll_top
            .min(self.rows.len().saturating_sub(self.viewport))
            .clamp(
                (self.selected + 1).saturating_sub(self.viewport),
                self.selected,
            );
    }

    fn scroll_to_top(&mut self, top: usize, height: usize) -> bool {
        self.viewport = height;
        let changed = self.scroll_top != top;
        self.scroll_top = top;
        self.selected = self.selected.clamp(top, top + height - 1);
        changed
    }

    pub(crate) fn select_row(&mut self, idx: usize) -> Option<bool> {
        self.visible_targets.get(idx)?;
        let changed = self.selected != idx;
        self.selected = idx;
        Some(changed)
    }
}

fn session_key(s: &CliSessionCandidate) -> (CliAgentKind, String) {
    (s.agent, s.session_id.clone())
}

fn stamp_seats(items: &mut [CliSessionCandidate], tags: &HashMap<(CliAgentKind, String), String>) {
    for s in items {
        s.stackbite_seat = tags.get(&session_key(s)).cloned();
    }
}

fn api_row(status: &SettingsStatus) -> DropdownItem {
    let mark = if status.reply_backend.is_cli() {
        "  "
    } else {
        "✓ "
    };
    DropdownItem::enabled(format!("{mark}API · {}", status.reply_model))
}

impl TuiState {
    pub(crate) fn open_coach(&mut self, now: Instant) -> (bool, TuiAction) {
        self.live.coach_error = None;
        let tab = self
            .last_coach_tab
            .unwrap_or(match self.settings_status.reply_backend {
                ReplyBackend::CliSession { agent, .. } => CoachTab::from_agent(agent),
                ReplyBackend::Api => CoachTab::Seats,
            });
        let picker = CoachPickerState::new(&self.settings_status, tab);
        if self.settings_open {
            self.settings.sub_view = SettingsSubView::CoachPicker(picker);
        } else {
            self.live.coach_panel = Some(picker);
        }
        self.switch_coach_tab(tab, now)
    }

    fn coach_picker_mut(&mut self) -> Option<(&mut CoachPickerState, &SettingsStatus)> {
        let picker = match &mut self.settings.sub_view {
            SettingsSubView::CoachPicker(p) => p,
            _ => self.live.coach_panel.as_mut()?,
        };
        Some((picker, &self.settings_status))
    }

    fn rebuild_coach(&mut self, data: CachedCoachTab, previous: Option<(CliAgentKind, String)>) {
        let Some((picker, status)) = self.coach_picker_mut() else {
            return;
        };
        let mut selected = 0;
        let query = picker.filter.to_lowercase();
        let mut rows = Vec::new();
        let mut targets = Vec::new();
        let api = api_row(status);
        if api.label.to_lowercase().contains(&query) {
            rows.push(api);
            targets.push(CoachRowTarget::Api);
        }
        let now = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as u64;
        for (i, s) in data.sessions.iter().enumerate() {
            if !query.is_empty()
                && ![
                    s.agent.as_str(),
                    s.agent.label(),
                    &s.safe_label,
                    &s.title,
                    &s.session_id,
                    s.stackbite_seat.as_deref().unwrap_or_default(),
                ]
                .iter()
                .any(|value| value.to_lowercase().contains(&query))
            {
                continue;
            }
            targets.push(CoachRowTarget::Session(i));
            let active = matches!(
                &status.reply_backend,
                ReplyBackend::CliSession { agent, session_id, .. }
                    if *agent == s.agent && *session_id == s.session_id
            );
            if previous
                .as_ref()
                .is_some_and(|(agent, id)| *agent == s.agent && *id == s.session_id)
            {
                selected = rows.len();
            }
            let mark = if active { "✓ " } else { "  " };
            let seat = if s.stackbite_seat.is_some() {
                "[SB] "
            } else {
                ""
            };
            let minutes = now.saturating_sub(s.updated_ms) / 60_000;
            let age = match minutes {
                0 => "now".into(),
                1..60 => format!("{minutes}m"),
                60..1440 => format!("{}h", minutes / 60),
                _ => format!("{}d", minutes / 1440),
            };
            rows.push(DropdownItem::with_detail(
                format!("{mark}{seat}{} · {}", s.agent.as_str(), s.safe_label),
                format!(
                    "{age}  {}",
                    truncate_to_width(s.title.lines().next().unwrap_or_default(), 80)
                ),
                true,
            ));
        }
        picker.selected = selected;
        picker.visible_targets = Arc::new(targets);
        picker.rows = rows.into();
        picker.data = data;
        picker.sync_scroll(picker.viewport);
    }

    pub(crate) fn switch_coach_tab(&mut self, tab: CoachTab, now: Instant) -> (bool, TuiAction) {
        let cancel = self.cancel_pending_request();
        let cached = self.coach_cache.get(&tab).cloned();
        let refresh = tab == CoachTab::Seats;
        let fetch = refresh || cached.is_none();
        let Some((p, _)) = self.coach_picker_mut() else {
            return (false, TuiAction::None);
        };
        p.tab = tab;
        p.filter.clear();
        p.filtering = false;
        self.rebuild_coach(cached.unwrap_or_default(), None);
        self.last_coach_tab = Some(tab);
        let action = if fetch {
            self.request_page(tab, 0, refresh, now)
        } else {
            cancel.map_or(TuiAction::None, TuiAction::Settings)
        };
        (true, action)
    }

    pub(crate) fn cancel_pending_request(&mut self) -> Option<SettingsCommand> {
        let (p, _) = self.coach_picker_mut()?;
        let (tab, _, refresh) = p.pending_request.take()?;
        p.loading = false;
        if refresh {
            self.coach_cache.remove(&tab);
        }
        Some(SettingsCommand::Cancel)
    }

    fn request_page(
        &mut self,
        tab: CoachTab,
        offset: usize,
        refresh: bool,
        now: Instant,
    ) -> TuiAction {
        let Some((p, _)) = self.coach_picker_mut() else {
            return TuiAction::None;
        };
        p.loading = true;
        p.pending_request = Some((tab, offset, refresh));
        p.data.problems.clear();
        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
        TuiAction::Settings(SettingsCommand::ListCliSessions {
            tab,
            offset,
            limit: COACH_PAGE_SIZE,
            refresh,
        })
    }

    pub(crate) fn coach_failed(&mut self, reason: String) -> bool {
        let Some((p, _)) = self.coach_picker_mut() else {
            return false;
        };
        if p.pending_request.take().is_none() {
            return false;
        }
        p.loading = false;
        p.data.problems = vec![reason];
        true
    }

    pub(crate) fn apply_page(&mut self, mut page: CliSessionPage) -> bool {
        let Some((p, _)) = self.coach_picker_mut() else {
            return false;
        };
        let tab = page.tab;
        if !p
            .pending_request
            .is_some_and(|(t, off, _)| t == tab && off == page.offset)
        {
            return false;
        }
        p.loading = false;
        p.pending_request = None;
        let previous = p.session(p.selected).map(session_key);
        // Release the view's reference so appending can reuse the cached vector.
        p.data.sessions = Arc::default();
        let first = page.offset == 0;
        if let (CoachTab::Seats, 0, Some(tags)) = (tab, page.offset, page.seat_tags) {
            self.known_seat_tags = tags
                .into_iter()
                .map(|(agent, id, role)| ((agent, id), role))
                .collect();
            for (&key, data) in &mut self.coach_cache {
                if key != CoachTab::Seats {
                    stamp_seats(
                        Arc::make_mut(&mut data.sessions).as_mut_slice(),
                        &self.known_seat_tags,
                    );
                }
            }
        } else if tab != CoachTab::Seats {
            stamp_seats(&mut page.items, &self.known_seat_tags);
        }
        let data = self.coach_cache.entry(tab).or_default();
        let failed = first
            && page.items.is_empty()
            && !page.problems.is_empty()
            && !data.sessions.is_empty();
        data.problems = page.problems;
        if !failed {
            if first {
                data.sessions = Arc::new(page.items);
            } else {
                let mut seen: HashSet<_> = data.sessions.iter().map(session_key).collect();
                Arc::make_mut(&mut data.sessions).extend(
                    page.items
                        .into_iter()
                        .filter(|s| seen.insert(session_key(s))),
                );
            }
            data.next_offset = page.next_offset;
            data.total = page.total;
            data.has_more = page.has_more;
        }
        let data = data.clone();
        self.rebuild_coach(data, previous);
        true
    }

    fn maybe_load_more(&mut self) -> TuiAction {
        let Some((p, _)) = self.coach_picker_mut() else {
            return TuiAction::None;
        };
        let near_end = p.rows.is_empty()
            || p.selected.saturating_add(5) >= p.rows.len()
            || p.scroll_top.saturating_add(p.viewport) >= p.rows.len();
        if !p.loading && p.data.has_more && near_end {
            let (tab, offset) = (p.tab, p.data.next_offset);
            return self.request_page(tab, offset, false, Instant::now());
        }
        TuiAction::None
    }

    pub(crate) fn coach_scroll_to_top(
        &mut self,
        top: usize,
        height: usize,
        sb_height: u16,
    ) -> (bool, TuiAction) {
        let Some((p, _)) = self.coach_picker_mut() else {
            return (false, TuiAction::None);
        };
        let top = if sb_height <= 1 {
            p.rows.len().saturating_sub(1)
        } else {
            top
        };
        let changed = p.scroll_to_top(top, height);
        let action = self.maybe_load_more();
        (changed || action != TuiAction::None, action)
    }

    pub(crate) fn handle_coach_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        if let Some((p, _)) = self.coach_picker_mut().filter(|(p, _)| p.filtering) {
            let plain = !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            match key.code {
                KeyCode::Esc => {
                    p.filtering = false;
                    p.filter.clear();
                }
                KeyCode::Backspace => {
                    p.filter.pop();
                }
                KeyCode::Char(ch) if plain && !ch.is_control() => p.filter.push(ch),
                _ => return self.coach_binding(key),
            }
            let previous = p.session(p.selected).map(session_key);
            let data = p.data.clone();
            self.rebuild_coach(data, previous);
            return (true, TuiAction::None);
        }
        self.coach_binding(key)
    }

    fn coach_binding(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        if let Some(Action::Settings(action)) =
            keymap::lookup(self.active_key_context(), &key).map(|b| b.action)
        {
            return self.perform_coach(action);
        }
        (false, TuiAction::None)
    }

    pub(crate) fn perform_coach(&mut self, action: SettingsAction) -> (bool, TuiAction) {
        use SettingsAction::*;
        let Some((p, _)) = self.coach_picker_mut() else {
            return (false, TuiAction::None);
        };
        let last = p.rows.len().saturating_sub(1);
        let tab = p.tab;
        match action {
            MoveUp => p.selected = p.selected.saturating_sub(1),
            MoveDown => p.selected = (p.selected + 1).min(last),
            First => p.selected = 0,
            Last => p.selected = last,
            PageUp => p.selected = p.selected.saturating_sub(p.viewport),
            PageDown => p.selected = (p.selected + p.viewport).min(last),
            CoachTools
                if p.session(p.selected)
                    .is_some_and(|s| s.agent.supports_tool_mode(CliToolMode::NoTools)) =>
            {
                p.preferred_tool_mode = p.preferred_tool_mode.toggle();
            }
            CoachPrevTab => return self.switch_coach_tab(tab.prev(), Instant::now()),
            CoachNextTab => return self.switch_coach_tab(tab.next(), Instant::now()),
            CoachFilter => p.filtering = true,
            CoachRefresh => return (true, self.request_page(tab, 0, true, Instant::now())),
            Confirm if p.visible_targets.get(p.selected).is_none() => {
                return (false, TuiAction::None)
            }
            Cancel | Confirm => {
                let save = (action == Confirm)
                    .then(|| SettingsCommand::SetReplyBackend(p.apply_selection()));
                let cancel = self.cancel_pending_request();
                let result = save.or(cancel).map_or(TuiAction::None, TuiAction::Settings);
                if self.settings_open {
                    self.settings.sub_view = SettingsSubView::Overview;
                } else {
                    self.live.coach_panel = None;
                }
                return (true, result);
            }
            _ => return (false, TuiAction::None),
        }
        p.sync_scroll(p.viewport);
        if matches!(action, MoveDown | PageDown | Last) {
            return (true, self.maybe_load_more());
        }
        (true, TuiAction::None)
    }

    pub(crate) fn handle_coach_paste(&mut self, text: &str) -> bool {
        let Some((p, _)) = self.coach_picker_mut() else {
            return false;
        };
        if !p.filtering {
            return false;
        }
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return false;
        }
        p.filter.push_str(&clean);
        let data = p.data.clone();
        self.rebuild_coach(data, None);
        true
    }

    pub(crate) fn mouse_coach(&mut self, idx: usize, input: MouseInput) -> (bool, TuiAction) {
        let action = match input {
            MouseInput::Wheel { down: true, .. } => SettingsAction::MoveDown,
            MouseInput::Wheel { down: false, .. } => SettingsAction::MoveUp,
            MouseInput::Click { .. } | MouseInput::DoubleClick { .. }
                if self
                    .live
                    .coach_panel
                    .as_mut()
                    .and_then(|p| p.select_row(idx))
                    .is_some() =>
            {
                SettingsAction::Confirm
            }
            _ => return (false, TuiAction::None),
        };
        self.perform_coach(action)
    }
}

pub(super) fn render_panel(area: Rect, state: &mut TuiState, buf: &mut Buffer) -> u16 {
    let theme = state.theme();
    let Some(p) = &mut state.live.coach_panel else {
        return 0;
    };
    let header = usize::from(area.height > 2);
    let footer = usize::from(area.height > 1);
    let problem = usize::from(!p.problems().is_empty() && area.height > 3);
    let count = p
        .rows
        .len()
        .min(8)
        .min(usize::from(area.height).saturating_sub(header + footer + problem));
    let height = (count + header + footer + problem) as u16;
    p.sync_scroll(count);
    let mut y = area.bottom() - height;
    let width = usize::from(area.width);
    if header > 0 {
        p.render_tabs(
            Rect::new(area.x, y, area.width, 1),
            theme,
            &mut state.hit_map,
            buf,
        );
        y += 1;
    }
    for idx in p.scroll_top..p.scroll_top + count {
        let row = &p.rows[idx];
        let rect = Rect::new(area.x, y, area.width, 1);
        let bg = if idx == p.selected {
            theme.selected()
        } else {
            Default::default()
        };
        buf.set_style(rect, bg);
        let label = truncate_to_width(&row.label, width);
        let (x, _) = buf.set_stringn(area.x, y, label, width, theme.body().patch(bg));
        p.accent_seat(idx, rect, theme, buf);
        if area.right() - x > 2 {
            buf.set_stringn(
                x + 2,
                y,
                &row.detail,
                usize::from(area.right() - x - 2),
                theme.muted().patch(bg),
            );
        }
        state.hit_map.push(rect, HitTarget::CoachPickerRow(idx));
        y += 1;
    }
    if footer > 0 {
        buf.set_stringn(
            area.x,
            y,
            p.status_line(&state.throbber_state, area.width),
            width,
            theme.primary(),
        );
        y += 1;
    }
    if problem > 0 {
        buf.set_stringn(area.x, y, p.problems().join(" · "), width, theme.muted());
    }
    height
}
