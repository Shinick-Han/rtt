//! Live tab and F10 language panel keyboard handlers.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{Lang, UiCommand};
use rtt_session_core::{CaptionLocaleState, SessionCommand};

use crate::keymap::{
    Action, Binding, BindingId, GlobalBinding, HintCandidates, HintItem, KeyContext, KeyMatch,
    ModMatch, ScrollStep,
};
use crate::state::{
    LangPanelRow, LangPanelState, LiveFocus, TuiAction, TuiState, COPY_FEEDBACK_DURATION,
};

/// Live-screen binding identifiers (`screens-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveBinding {
    Clear,
    LangPanel,
    Reply,
    NotesPane,
    FocusTranslation,
    FocusNotes,
    ScrollLineUp,
    ScrollPageUp,
    ScrollLineDown,
    ScrollPageDown,
    Home,
    End,
}

const B_ENTER_REPLY: BindingId = BindingId::Live(LiveBinding::Reply);
const B_F10_LANG: BindingId = BindingId::Live(LiveBinding::LangPanel);
const B_CTRL_L_CLEAR: BindingId = BindingId::Live(LiveBinding::Clear);
const B_N_NOTES: BindingId = BindingId::Live(LiveBinding::NotesPane);
const B_F2_RECORD: BindingId = BindingId::Global(GlobalBinding::Record);
const B_F9_MIC: BindingId = BindingId::Global(GlobalBinding::CycleMic);
const B_TAB_NEXT: BindingId = BindingId::Global(GlobalBinding::NextTab);
const B_F8_SUMMARY: BindingId = BindingId::Global(GlobalBinding::Summary);

/// Bindings active in [`KeyContext::LiveIdle`].
const LIVE_IDLE_BINDINGS: &[Binding] = &[
    Binding {
        id: B_CTRL_L_CLEAR,
        keys: &[
            KeyMatch::new(KeyCode::Char('l'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('L'), ModMatch::CtrlNoAlt),
            // hangul-ok-begin: Korean IME key alias for Ctrl+L (B-3)
            KeyMatch::new(KeyCode::Char('ㅣ'), ModMatch::CtrlNoAlt),
            // hangul-ok-end
        ],
        hint_key: "Ctrl+L",
        hint_label: " Clear",
        clickable: true,
        action: Action::ClearLive,
    },
    Binding {
        id: B_F10_LANG,
        keys: &[KeyMatch::new(KeyCode::F(10), ModMatch::NoCtrlAlt)],
        hint_key: "F10",
        hint_label: " Lang",
        clickable: true,
        action: Action::OpenLangPanel,
    },
    Binding {
        id: B_ENTER_REPLY,
        keys: &[
            KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char(' '), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('r'), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('R'), ModMatch::NoCtrlAlt),
            // hangul-ok-begin: Korean IME key alias for r (B-3)
            KeyMatch::new(KeyCode::Char('ㄱ'), ModMatch::NoCtrlAlt),
            // hangul-ok-end
        ],
        hint_key: "Enter",
        hint_label: " Reply",
        clickable: true,
        action: Action::Reply,
    },
    Binding {
        id: B_N_NOTES,
        keys: &[
            KeyMatch::new(KeyCode::Char('n'), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('N'), ModMatch::NoCtrlAlt),
            // hangul-ok-begin: Korean IME key alias for n (liveui-plan L-6)
            KeyMatch::new(KeyCode::Char('ㅜ'), ModMatch::NoCtrlAlt),
            // hangul-ok-end
        ],
        hint_key: "n",
        hint_label: " Notes",
        clickable: true,
        action: Action::ToggleNotesPane,
    },
    Binding {
        id: BindingId::Live(LiveBinding::FocusTranslation),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::Focus(LiveFocus::Translation),
    },
    Binding {
        id: BindingId::Live(LiveBinding::FocusNotes),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::Focus(LiveFocus::Notes),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ScrollLineUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::Any)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ScrollPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::Any)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::ScrollUp(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ScrollLineDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::Any)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Line),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ScrollPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::Any)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::ScrollDown(ScrollStep::Page),
    },
    Binding {
        id: BindingId::Live(LiveBinding::Home),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Home,
    },
    Binding {
        id: BindingId::Live(LiveBinding::End),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::Any)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::End,
    },
];

const LIVE_IDLE_HINTS_WIDE: HintCandidates = &[
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
        HintItem::Sep,
        HintItem::Full(B_F10_LANG),
        HintItem::Sep,
        HintItem::Full(B_CTRL_L_CLEAR),
        HintItem::Sep,
        HintItem::Full(B_F8_SUMMARY),
        HintItem::Sep,
        HintItem::Full(B_N_NOTES),
    ],
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
        HintItem::Sep,
        HintItem::Full(B_F10_LANG),
        HintItem::Sep,
        HintItem::Full(B_CTRL_L_CLEAR),
    ],
];

const LIVE_IDLE_HINTS_NARROW: HintCandidates = &[
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
        HintItem::Sep,
        HintItem::Full(B_F10_LANG),
        HintItem::Sep,
        HintItem::Full(B_CTRL_L_CLEAR),
    ],
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
        HintItem::Sep,
        HintItem::Full(B_F10_LANG),
    ],
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
    ],
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
    ],
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
    ],
    &[
        HintItem::KeyOnly(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::KeyOnly(B_TAB_NEXT),
    ],
];

/// Returns Live-screen bindings for `ctx` (M0 converts `LiveIdle`; remaining contexts move in M1).
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::LiveIdle => LIVE_IDLE_BINDINGS,
        _ => &[],
    }
}

/// Returns Live-screen hint candidates for `ctx` at frame interior width `inner_w`.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::LiveIdle if inner_w >= 100 => LIVE_IDLE_HINTS_WIDE,
        KeyContext::LiveIdle => LIVE_IDLE_HINTS_NARROW,
        _ => &[],
    }
}

/// Performs a Live-screen [`Action`] on `state` (`screens-plan` 4.2 A-1).
pub(crate) fn perform(state: &mut TuiState, action: Action, _now: Instant) -> (bool, TuiAction) {
    match action {
        Action::ClearLive => {
            let keep_from = state.clear_live();
            (true, TuiAction::Command(UiCommand::ClearLive { keep_from }))
        }
        Action::OpenLangPanel => {
            state.open_lang_panel();
            (true, TuiAction::None)
        }
        Action::Reply => {
            if let Some(cmd) = state.trigger_reply_request() {
                (false, TuiAction::Command(cmd))
            } else {
                (false, TuiAction::None)
            }
        }
        Action::ToggleNotesPane => (state.toggle_notes_pane(), TuiAction::None),
        Action::Focus(focus) => (state.set_live_focus(focus), TuiAction::None),
        Action::ScrollUp(ScrollStep::Line) => {
            if state.live_focus() == LiveFocus::Notes {
                (state.notes_scroll_up(1), TuiAction::None)
            } else {
                (state.scroll_up(1), TuiAction::None)
            }
        }
        Action::ScrollUp(ScrollStep::Page) => {
            if state.live_focus() == LiveFocus::Notes {
                let page = state.live.notes_viewport_height.saturating_sub(1).max(1);
                (state.notes_scroll_up(page), TuiAction::None)
            } else {
                let page = state.live.last_viewport_height.saturating_sub(1).max(1);
                (state.scroll_up(page), TuiAction::None)
            }
        }
        Action::ScrollDown(ScrollStep::Line) => {
            if state.live_focus() == LiveFocus::Notes {
                (state.notes_scroll_down(1), TuiAction::None)
            } else {
                (state.scroll_down(1), TuiAction::None)
            }
        }
        Action::ScrollDown(ScrollStep::Page) => {
            if state.live_focus() == LiveFocus::Notes {
                let page = state.live.notes_viewport_height.saturating_sub(1).max(1);
                (state.notes_scroll_down(page), TuiAction::None)
            } else {
                let page = state.live.last_viewport_height.saturating_sub(1).max(1);
                (state.scroll_down(page), TuiAction::None)
            }
        }
        Action::Home => {
            // L-7: Home scrolls to top only when the notes pane is focused.
            if state.live_focus() == LiveFocus::Notes {
                (state.notes_scroll_home(), TuiAction::None)
            } else {
                (false, TuiAction::None)
            }
        }
        Action::End => {
            if state.live_focus() == LiveFocus::Notes {
                (state.notes_scroll_end(), TuiAction::None)
            } else {
                let max_scroll = state
                    .live
                    .last_total_lines
                    .saturating_sub(state.live.last_viewport_height);
                let changed = !state.live.follow || state.live.scroll_top != max_scroll;
                state.live.follow = true;
                state.live.scroll_top = max_scroll;
                (changed, TuiAction::None)
            }
        }
        _ => (false, TuiAction::None),
    }
}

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
