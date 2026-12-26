//! Shared Live and Settings reply coach selection.

use std::sync::Arc;
use std::time::Instant;

use ratatui::{buffer::Buffer, layout::Rect};
use rtt_core::{CliAgentKind, CliSessionCandidate, CliToolMode, ReplyBackend};
use rtt_session_core::{SettingsCommand, SettingsStatus};
use throbber_widgets_tui::{Throbber, ThrobberState, BRAILLE_SIX};
use time::OffsetDateTime;

use crate::hit::{HitTarget, MouseInput};
use crate::screens::settings::{keys::SettingsAction, DropdownItem, SettingsSubView};
use crate::state::{TuiAction, TuiState, SPINNER_TICK_INTERVAL};
use crate::theme::Theme;
use crate::wrap::truncate_to_width;

/// Shared picker. Row zero is API, followed by the discovered sessions in backend order.
#[derive(Debug, Clone, PartialEq)]
pub struct CoachPickerState {
    // Settings clones its view every frame, so share the discovery snapshot.
    sessions: Arc<[CliSessionCandidate]>,
    pub(crate) rows: Arc<[DropdownItem]>,
    pub(crate) selected: usize,
    pub(crate) scroll_top: usize,
    viewport: usize,
    pub(crate) loading: bool,
    preferred_tool_mode: CliToolMode,
    pub(crate) problems: Vec<String>,
}

impl CoachPickerState {
    pub(crate) fn new(status: &SettingsStatus) -> Self {
        let preferred_tool_mode = match status.reply_backend {
            ReplyBackend::CliSession {
                agent, tool_mode, ..
            } if agent != CliAgentKind::Codex => tool_mode,
            _ => CliToolMode::NoTools,
        };
        Self {
            sessions: Arc::default(),
            rows: Arc::from([api_row(status)]),
            selected: 0,
            scroll_top: 0,
            viewport: 8,
            loading: true,
            preferred_tool_mode,
            problems: Vec::new(),
        }
    }

    fn session(&self, row: usize) -> Option<&CliSessionCandidate> {
        self.sessions.get(row.checked_sub(1)?)
    }

    fn effective_tool_mode(&self, row: usize) -> CliToolMode {
        if self
            .session(row)
            .is_some_and(|s| s.agent == CliAgentKind::Codex)
        {
            CliToolMode::ReadOnly
        } else {
            self.preferred_tool_mode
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

    pub(crate) fn status_line(&self, spinner: &ThrobberState) -> String {
        let mut text = match self.session(self.selected) {
            Some(s) if s.agent == CliAgentKind::Codex => "Tools: Read-only (Codex)".into(),
            Some(_) => format!("Tools: {} · t Toggle", self.preferred_tool_mode.label()),
            None => "Reply coach".into(),
        };
        text.push_str(" · r Refresh");
        if self.loading {
            let symbol = Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .to_symbol_span(spinner);
            text = format!("{} Loading… · {text}", symbol.content);
        }
        text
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

    pub(crate) fn scroll_to_top(&mut self, top: usize, height: usize) -> bool {
        let changed = self.scroll_top != top;
        self.scroll_top = top;
        self.selected = self.selected.clamp(top, top + height - 1);
        changed
    }

    pub(crate) fn select_row(&mut self, idx: usize) -> Option<bool> {
        if idx >= self.rows.len() {
            return None;
        }
        let changed = self.selected != idx;
        self.selected = idx;
        Some(changed)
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
        let picker = CoachPickerState::new(&self.settings_status);
        if self.settings_open {
            self.settings.sub_view = SettingsSubView::CoachPicker(picker);
        } else {
            self.live.coach_panel = Some(picker);
        }
        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
        (
            true,
            TuiAction::Settings(SettingsCommand::ListCliSessions {
                tab: rtt_core::CoachTab::Seats,
                offset: 0,
                limit: 25,
                refresh: true,
            }),
        )
    }

    fn coach_picker_mut(&mut self) -> Option<(&mut CoachPickerState, &SettingsStatus)> {
        let picker = match &mut self.settings.sub_view {
            SettingsSubView::CoachPicker(p) => p,
            _ => self.live.coach_panel.as_mut()?,
        };
        Some((picker, &self.settings_status))
    }

    pub(crate) fn update_coaches(
        &mut self,
        items: Vec<CliSessionCandidate>,
        problems: Vec<String>,
    ) -> bool {
        let Some((picker, status)) = self.coach_picker_mut() else {
            return false;
        };
        let previous = picker.session(picker.selected);
        let mut selected = 0;
        let mut rows = vec![api_row(status)];
        let now = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as u64;
        for s in &items {
            let active = matches!(
                &status.reply_backend,
                ReplyBackend::CliSession { agent, session_id, .. }
                    if *agent == s.agent && *session_id == s.session_id
            );
            if previous.is_some_and(|old| old.agent == s.agent && old.session_id == s.session_id) {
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
        picker.sessions = items.into();
        picker.rows = rows.into();
        picker.problems = problems;
        picker.loading = false;
        true
    }

    pub(crate) fn perform_coach(&mut self, action: SettingsAction) -> (bool, TuiAction) {
        use SettingsAction::*;
        let Some((p, _)) = self.coach_picker_mut() else {
            return (false, TuiAction::None);
        };
        let last = p.sessions.len();
        match action {
            MoveUp => p.selected = p.selected.saturating_sub(1),
            MoveDown => p.selected = (p.selected + 1).min(last),
            First => p.selected = 0,
            Last => p.selected = last,
            PageUp => p.selected = p.selected.saturating_sub(p.viewport),
            PageDown => p.selected = (p.selected + p.viewport).min(last),
            CoachTools
                if p.session(p.selected)
                    .is_some_and(|s| s.agent != CliAgentKind::Codex) =>
            {
                p.preferred_tool_mode = p.preferred_tool_mode.toggle();
            }
            CoachRefresh => {
                p.loading = true;
                p.problems.clear();
                self.next_spinner_tick = Some(Instant::now() + SPINNER_TICK_INTERVAL);
                return (
                    true,
                    TuiAction::Settings(SettingsCommand::ListCliSessions {
                        tab: rtt_core::CoachTab::Seats,
                        offset: 0,
                        limit: 25,
                        refresh: true,
                    }),
                );
            }
            Cancel | Confirm => {
                let result = if action == Confirm {
                    TuiAction::Settings(SettingsCommand::SetReplyBackend(p.apply_selection()))
                } else if p.loading {
                    TuiAction::Settings(SettingsCommand::Cancel)
                } else {
                    TuiAction::None
                };
                if self.settings_open {
                    self.settings.sub_view = SettingsSubView::Overview;
                } else {
                    self.live.coach_panel = None;
                }
                return (true, result);
            }
            _ => return (false, TuiAction::None),
        }
        (true, TuiAction::None)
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
    let footer = usize::from(area.height > 1);
    let problem = usize::from(!p.problems.is_empty() && area.height > 2);
    let count = p
        .rows
        .len()
        .min(8)
        .min(usize::from(area.height) - footer - problem);
    let height = (count + footer + problem) as u16;
    p.sync_scroll(count);
    let mut y = area.bottom() - height;
    let width = usize::from(area.width);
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
            p.status_line(&state.throbber_state),
            width,
            theme.primary(),
        );
        y += 1;
    }
    if problem > 0 {
        buf.set_stringn(area.x, y, p.problems.join(" · "), width, theme.muted());
    }
    height
}
