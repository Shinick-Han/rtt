//! Live tab and F10 language panel keyboard handlers.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{Lang, UiCommand};
use rtt_session_core::{CaptionLocaleState, SessionCommand};

use crate::state::{
    LangPanelRow, LangPanelState, LiveFocus, TuiAction, TuiState, COPY_FEEDBACK_DURATION,
};

impl TuiState {
    pub(crate) fn open_lang_panel(&mut self) {
        // Opening the language panel closes the reply dock if it is open (U-L1, T-1).
        self.live.reply_open = false;
        self.live.copied_index = None;
        self.live.copied_until = None;

        let current_caption = match &self.language_status.caption {
            CaptionLocaleState::Set(loc) => Some(*loc),
            CaptionLocaleState::Applying { to }
            | CaptionLocaleState::NeedsRestart { to }
            | CaptionLocaleState::Failed { to, .. } => Some(*to),
            CaptionLocaleState::Unknown => None,
        };
        let selected_caption = match current_caption {
            Some(loc) if self.language_status.installed.contains(&loc) => Some(loc),
            Some(loc) if self.language_status.installed.is_empty() => Some(loc),
            _ => self.language_status.installed.first().copied(),
        };
        let original_caption = current_caption.or(selected_caption);

        self.live.lang_panel = Some(LangPanelState {
            selected_row: LangPanelRow::Caption,
            selected_caption,
            original_caption,
            selected_target: self.language_status.target,
            original_target: self.language_status.target,
        });
    }

    fn cycle_lang_panel_value(&mut self, forward: bool) -> bool {
        let Some(ref mut panel) = self.live.lang_panel else {
            return false;
        };
        match panel.selected_row {
            LangPanelRow::Caption => {
                let installed = &self.language_status.installed;
                if installed.len() <= 1 {
                    return false;
                }
                let cur = panel
                    .selected_caption
                    .and_then(|loc| installed.iter().position(|&c| c == loc))
                    .unwrap_or(0);
                let next = if forward {
                    (cur + 1) % installed.len()
                } else {
                    (cur + installed.len() - 1) % installed.len()
                };
                let next_loc = installed[next];
                let changed = panel.selected_caption != Some(next_loc);
                panel.selected_caption = Some(next_loc);
                changed
            }
            LangPanelRow::Target => {
                let cur = Lang::ALL
                    .iter()
                    .position(|&l| l == panel.selected_target)
                    .unwrap_or(0);
                let len = Lang::ALL.len();
                let next = if forward {
                    (cur + 1) % len
                } else {
                    (cur + len - 1) % len
                };
                let next_lang = Lang::ALL[next];
                let changed = panel.selected_target != next_lang;
                panel.selected_target = next_lang;
                changed
            }
        }
    }

    pub(crate) fn handle_lang_panel_key(&mut self, key: KeyEvent) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.live.lang_panel = None;
                (true, TuiAction::None)
            }
            KeyCode::Up if no_ctrl_alt => {
                if let Some(ref mut panel) = self.live.lang_panel {
                    let changed = panel.selected_row != LangPanelRow::Caption;
                    panel.selected_row = LangPanelRow::Caption;
                    return (changed, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Down if no_ctrl_alt => {
                if let Some(ref mut panel) = self.live.lang_panel {
                    let changed = panel.selected_row != LangPanelRow::Target;
                    panel.selected_row = LangPanelRow::Target;
                    return (changed, TuiAction::None);
                }
                (false, TuiAction::None)
            }
            KeyCode::Left if no_ctrl_alt => (self.cycle_lang_panel_value(false), TuiAction::None),
            KeyCode::Right if no_ctrl_alt => (self.cycle_lang_panel_value(true), TuiAction::None),
            KeyCode::Enter if no_ctrl_alt => {
                let Some(panel) = self.live.lang_panel.take() else {
                    return (false, TuiAction::None);
                };
                let mut cmds = Vec::new();
                if let Some(loc) = panel.selected_caption {
                    if panel.original_caption != Some(loc) {
                        cmds.push(SessionCommand::SetCaptionLocale(loc));
                    }
                }
                if panel.selected_target != panel.original_target {
                    cmds.push(SessionCommand::SetTarget(panel.selected_target));
                }
                if !cmds.is_empty() {
                    self.session_alert = None;
                    self.lang_alert_active = false;
                }
                let action = match cmds.len() {
                    0 => TuiAction::None,
                    1 => TuiAction::Session(cmds.remove(0)),
                    _ => TuiAction::Sessions(cmds),
                };
                (true, action)
            }
            _ => (false, TuiAction::None),
        }
    }

    pub(crate) fn handle_live_key(
        &mut self,
        key: KeyEvent,
        no_ctrl_alt: bool,
        now: Instant,
    ) -> (bool, TuiAction) {
        let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        // hangul-ok-begin: Korean IME key aliases for Ctrl+L and r (B-3)
        if ctrl_only && matches!(key.code, KeyCode::Char('l' | 'L' | 'ㅣ')) {
            let keep_from = self.clear_live();
            return (true, TuiAction::Command(UiCommand::ClearLive { keep_from }));
        }

        match key.code {
            KeyCode::F(10) if no_ctrl_alt => {
                self.open_lang_panel();
                (true, TuiAction::None)
            }
            KeyCode::Enter | KeyCode::Char(' ' | 'r' | 'R' | 'ㄱ') if no_ctrl_alt => {
                // hangul-ok-end
                if let Some(cmd) = self.trigger_reply_request() {
                    (false, TuiAction::Command(cmd))
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Char(c @ ('1' | '2' | '3')) if no_ctrl_alt => {
                if self.is_reply_open() {
                    let idx = usize::from((c as u8) - b'1');
                    if let Some((en, _)) = self.live.reply_options.get(idx) {
                        self.live.copied_index = Some(idx);
                        self.live.copied_until = Some(now + COPY_FEEDBACK_DURATION);
                        return (true, TuiAction::CopyToClipboard(en.clone()));
                    }
                }
                (false, TuiAction::None)
            }
            // hangul-ok-begin: Korean IME key alias for n (liveui-plan L-6)
            KeyCode::Char('n' | 'N' | 'ㅜ') if no_ctrl_alt => {
                // hangul-ok-end
                (self.toggle_notes_pane(), TuiAction::None)
            }
            KeyCode::Left if no_ctrl_alt && !self.is_reply_open() => {
                (self.set_live_focus(LiveFocus::Translation), TuiAction::None)
            }
            KeyCode::Right if no_ctrl_alt && !self.is_reply_open() => {
                (self.set_live_focus(LiveFocus::Notes), TuiAction::None)
            }
            KeyCode::Esc => {
                if self.is_reply_open() {
                    self.live.reply_open = false;
                    self.live.copied_index = None;
                    self.live.copied_until = None;
                    (true, TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::Up => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_up(1), TuiAction::None)
                } else {
                    (self.scroll_up(1), TuiAction::None)
                }
            }
            KeyCode::PageUp => {
                if self.live_focus() == LiveFocus::Notes {
                    let page = self.live.notes_viewport_height.saturating_sub(1).max(1);
                    (self.notes_scroll_up(page), TuiAction::None)
                } else {
                    let page = self.live.last_viewport_height.saturating_sub(1).max(1);
                    (self.scroll_up(page), TuiAction::None)
                }
            }
            KeyCode::Down => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_down(1), TuiAction::None)
                } else {
                    (self.scroll_down(1), TuiAction::None)
                }
            }
            KeyCode::PageDown => {
                if self.live_focus() == LiveFocus::Notes {
                    let page = self.live.notes_viewport_height.saturating_sub(1).max(1);
                    (self.notes_scroll_down(page), TuiAction::None)
                } else {
                    let page = self.live.last_viewport_height.saturating_sub(1).max(1);
                    (self.scroll_down(page), TuiAction::None)
                }
            }
            KeyCode::Home if no_ctrl_alt => {
                // L-7: Home scrolls to top only when the notes pane is focused.
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_home(), TuiAction::None)
                } else {
                    (false, TuiAction::None)
                }
            }
            KeyCode::End => {
                if self.live_focus() == LiveFocus::Notes {
                    (self.notes_scroll_end(), TuiAction::None)
                } else {
                    let max_scroll = self
                        .live
                        .last_total_lines
                        .saturating_sub(self.live.last_viewport_height);
                    let changed = !self.live.follow || self.live.scroll_top != max_scroll;
                    self.live.follow = true;
                    self.live.scroll_top = max_scroll;
                    (changed, TuiAction::None)
                }
            }
            _ => (false, TuiAction::None),
        }
    }
}
