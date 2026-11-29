//! Settings tab keyboard handler.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{Lang, ModelPurpose, NotesExport};
use rtt_session_core::{SessionCommand, SettingsCommand};

use crate::keymap::{Binding, HintCandidates, KeyContext};
use crate::screens::settings::{
    DestinationPickerAction, KeyInputAction, KeyInputState, ModelPickerAction,
    ReviewDbPickerAction, ReviewMenuAction, ReviewMenuState, SettingsRow, SettingsSubView,
};
use crate::state::{AlertLine, LangPanelRow, TuiAction, TuiState, SPINNER_TICK_INTERVAL};

/// Settings screen and sub-view binding identifiers (populated by W3 in M1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsBinding {}

/// Returns Settings bindings for `ctx` (populated by W3 in M1).
#[must_use]
pub(crate) fn bindings(_ctx: KeyContext) -> &'static [Binding] {
    &[]
}

/// Returns Settings hint candidates for `ctx` (populated by W3 in M1).
#[must_use]
pub(crate) fn hint_candidates(_ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    &[]
}

impl TuiState {
    pub(crate) fn handle_settings_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        let no_ctrl_alt = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);

        match &mut self.settings.sub_view {
            SettingsSubView::KeyInput(input) => {
                let was_busy = input.is_busy();
                let (changed, action) = input.handle_key(key);
                match action {
                    KeyInputAction::None => (changed, TuiAction::None),
                    KeyInputAction::Submit(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, TuiAction::Settings(cmd))
                    }
                    KeyInputAction::Cancel => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        if !self.live.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        let act = if was_busy {
                            TuiAction::Settings(SettingsCommand::Cancel)
                        } else {
                            TuiAction::None
                        };
                        (true, act)
                    }
                }
            }
            SettingsSubView::LoadingModels { .. } => {
                if key.code == KeyCode::Esc {
                    self.settings.sub_view = SettingsSubView::Overview;
                    if !self.live.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::LoadingDestinations => {
                if key.code == KeyCode::Esc {
                    self.settings.sub_view = SettingsSubView::Overview;
                    if !self.live.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::DestinationPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    DestinationPickerAction::None => (changed, TuiAction::None),
                    DestinationPickerAction::Cancel => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    DestinationPickerAction::Select(export) => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::SetExport(export)),
                        )
                    }
                }
            }
            SettingsSubView::ReviewMenu(menu) => {
                let (changed, action) = menu.handle_key(key);
                match action {
                    ReviewMenuAction::None => (changed, TuiAction::None),
                    ReviewMenuAction::Cancel => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    ReviewMenuAction::CheckNow => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::Settings(SettingsCommand::CheckReviews))
                    }
                    ReviewMenuAction::SelectDatabase => {
                        self.settings.sub_view = SettingsSubView::LoadingReviewDatabases {
                            enable_after_select: false,
                        };
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::ListReviewDatabases),
                        )
                    }
                    ReviewMenuAction::TurnOff => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::Settings(SettingsCommand::SetReview(false)))
                    }
                }
            }
            SettingsSubView::LoadingReviewDatabases { .. } => {
                if key.code == KeyCode::Esc {
                    self.settings.sub_view = SettingsSubView::Overview;
                    if !self.live.reply_generating {
                        self.next_spinner_tick = None;
                    }
                    return (true, TuiAction::Settings(SettingsCommand::Cancel));
                }
                (false, TuiAction::None)
            }
            SettingsSubView::ReviewDbPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    ReviewDbPickerAction::None => (changed, TuiAction::None),
                    ReviewDbPickerAction::Cancel => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        (true, TuiAction::None)
                    }
                    ReviewDbPickerAction::Select {
                        id,
                        title,
                        enable_after_select,
                    } => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        self.settings.pending_enable_review = enable_after_select;
                        (
                            true,
                            TuiAction::Settings(SettingsCommand::SetReviewDatabase { id, title }),
                        )
                    }
                }
            }
            SettingsSubView::ModelPicker(picker) => {
                let (changed, action) = picker.handle_key(key);
                match action {
                    ModelPickerAction::None => (changed, TuiAction::None),
                    ModelPickerAction::Send(cmd) => {
                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                        (true, TuiAction::Settings(cmd))
                    }
                    ModelPickerAction::Cancel => {
                        self.settings.sub_view = SettingsSubView::Overview;
                        if !self.live.reply_generating {
                            self.next_spinner_tick = None;
                        }
                        (true, TuiAction::Settings(SettingsCommand::Cancel))
                    }
                }
            }
            SettingsSubView::LangEdit {
                row,
                selected_caption,
                original_caption,
                selected_target,
                original_target,
            } => match key.code {
                KeyCode::Esc => {
                    self.settings.sub_view = SettingsSubView::Overview;
                    (true, TuiAction::None)
                }
                KeyCode::Left if no_ctrl_alt => match *row {
                    LangPanelRow::Caption => {
                        let installed = &self.language_status.installed;
                        if installed.len() <= 1 {
                            return (false, TuiAction::None);
                        }
                        let cur = selected_caption
                            .and_then(|loc| installed.iter().position(|&c| c == loc))
                            .unwrap_or(0);
                        let next = (cur + installed.len() - 1) % installed.len();
                        let next_loc = installed[next];
                        let changed = *selected_caption != Some(next_loc);
                        *selected_caption = Some(next_loc);
                        (changed, TuiAction::None)
                    }
                    LangPanelRow::Target => {
                        let cur = Lang::ALL
                            .iter()
                            .position(|&l| l == *selected_target)
                            .unwrap_or(0);
                        let next = (cur + Lang::ALL.len() - 1) % Lang::ALL.len();
                        let next_lang = Lang::ALL[next];
                        let changed = *selected_target != next_lang;
                        *selected_target = next_lang;
                        (changed, TuiAction::None)
                    }
                },
                KeyCode::Right if no_ctrl_alt => match *row {
                    LangPanelRow::Caption => {
                        let installed = &self.language_status.installed;
                        if installed.len() <= 1 {
                            return (false, TuiAction::None);
                        }
                        let cur = selected_caption
                            .and_then(|loc| installed.iter().position(|&c| c == loc))
                            .unwrap_or(0);
                        let next = (cur + 1) % installed.len();
                        let next_loc = installed[next];
                        let changed = *selected_caption != Some(next_loc);
                        *selected_caption = Some(next_loc);
                        (changed, TuiAction::None)
                    }
                    LangPanelRow::Target => {
                        let cur = Lang::ALL
                            .iter()
                            .position(|&l| l == *selected_target)
                            .unwrap_or(0);
                        let next = (cur + 1) % Lang::ALL.len();
                        let next_lang = Lang::ALL[next];
                        let changed = *selected_target != next_lang;
                        *selected_target = next_lang;
                        (changed, TuiAction::None)
                    }
                },
                KeyCode::Enter if no_ctrl_alt => {
                    let action = match *row {
                        LangPanelRow::Caption => match *selected_caption {
                            Some(loc) if *original_caption != Some(loc) => {
                                TuiAction::Session(SessionCommand::SetCaptionLocale(loc))
                            }
                            _ => TuiAction::None,
                        },
                        LangPanelRow::Target => {
                            if *selected_target != *original_target {
                                TuiAction::Session(SessionCommand::SetTarget(*selected_target))
                            } else {
                                TuiAction::None
                            }
                        }
                    };
                    self.settings.sub_view = SettingsSubView::Overview;
                    (true, action)
                }
                _ => (false, TuiAction::None),
            },
            SettingsSubView::Overview => {
                if !no_ctrl_alt {
                    return (false, TuiAction::None);
                }
                match key.code {
                    KeyCode::Up => {
                        let next = self.settings.selected_row.step(-1);
                        let cleared = self.settings.pending_key_remove.take().is_some();
                        let moved = next != self.settings.selected_row;
                        self.settings.selected_row = next;
                        if moved {
                            self.settings.alert = None;
                        }
                        (moved || cleared, TuiAction::None)
                    }
                    KeyCode::Down => {
                        let next = self.settings.selected_row.step(1);
                        let cleared = self.settings.pending_key_remove.take().is_some();
                        let moved = next != self.settings.selected_row;
                        self.settings.selected_row = next;
                        if moved {
                            self.settings.alert = None;
                        }
                        (moved || cleared, TuiAction::None)
                    }
                    KeyCode::Esc => {
                        let c1 = self.settings.pending_key_remove.take().is_some();
                        let c2 = self.settings.alert.take().is_some();
                        (c1 || c2, TuiAction::None)
                    }
                    KeyCode::Delete => {
                        let has_key = self.settings_status.key.is_some();
                        let (changed, cmd) = self.settings.press_delete_key(has_key, now);
                        match cmd {
                            Some(c) => (changed, TuiAction::Settings(c)),
                            None => (changed, TuiAction::None),
                        }
                    }
                    KeyCode::Left | KeyCode::Right
                        if matches!(
                            self.settings.selected_row,
                            SettingsRow::CaptionLocale | SettingsRow::TargetLang
                        ) =>
                    {
                        let forward = key.code == KeyCode::Right;
                        match self.settings.selected_row {
                            SettingsRow::CaptionLocale => {
                                let installed = &self.language_status.installed;
                                if installed.len() <= 1 {
                                    return (false, TuiAction::None);
                                }
                                let cur = self
                                    .current_caption_locale()
                                    .and_then(|loc| installed.iter().position(|&c| c == loc))
                                    .unwrap_or(0);
                                let next = if forward {
                                    (cur + 1) % installed.len()
                                } else {
                                    (cur + installed.len() - 1) % installed.len()
                                };
                                (
                                    true,
                                    TuiAction::Session(SessionCommand::SetCaptionLocale(
                                        installed[next],
                                    )),
                                )
                            }
                            SettingsRow::TargetLang => {
                                let cur = Lang::ALL
                                    .iter()
                                    .position(|&l| l == self.language_status.target)
                                    .unwrap_or(0);
                                let next = if forward {
                                    (cur + 1) % Lang::ALL.len()
                                } else {
                                    (cur + Lang::ALL.len() - 1) % Lang::ALL.len()
                                };
                                (
                                    true,
                                    TuiAction::Session(SessionCommand::SetTarget(Lang::ALL[next])),
                                )
                            }
                            _ => (false, TuiAction::None),
                        }
                    }
                    KeyCode::Enter => {
                        self.settings.pending_key_remove = None;
                        self.settings.alert = None;
                        match self.settings.selected_row {
                            SettingsRow::Provider | SettingsRow::Key => {
                                self.settings.sub_view =
                                    SettingsSubView::KeyInput(KeyInputState::new());
                                (true, TuiAction::None)
                            }
                            SettingsRow::TranslateModel
                            | SettingsRow::ReplyModel
                            | SettingsRow::NotesModel => {
                                if self.settings_status.key.is_none() {
                                    self.settings.alert = Some(AlertLine {
                                        text: "Set an API key first.".to_string(),
                                        is_error: false,
                                        is_raw: false,
                                    });
                                    return (true, TuiAction::None);
                                }
                                let purpose = match self.settings.selected_row {
                                    SettingsRow::TranslateModel => ModelPurpose::Translate,
                                    SettingsRow::ReplyModel => ModelPurpose::Reply,
                                    _ => ModelPurpose::Notes,
                                };
                                self.settings.sub_view = SettingsSubView::LoadingModels { purpose };
                                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                (true, TuiAction::Settings(SettingsCommand::Refresh))
                            }
                            SettingsRow::CaptionLocale => {
                                let cur = self.current_caption_locale();
                                self.settings.sub_view = SettingsSubView::LangEdit {
                                    row: LangPanelRow::Caption,
                                    selected_caption: cur,
                                    original_caption: cur,
                                    selected_target: self.language_status.target,
                                    original_target: self.language_status.target,
                                };
                                (true, TuiAction::None)
                            }
                            SettingsRow::TargetLang => {
                                let cur = self.current_caption_locale();
                                self.settings.sub_view = SettingsSubView::LangEdit {
                                    row: LangPanelRow::Target,
                                    selected_caption: cur,
                                    original_caption: cur,
                                    selected_target: self.language_status.target,
                                    original_target: self.language_status.target,
                                };
                                (true, TuiAction::None)
                            }
                            SettingsRow::NotesEnabled => {
                                let next = !self.settings_status.notes_enabled;
                                (
                                    true,
                                    TuiAction::Settings(SettingsCommand::SetNotesEnabled(next)),
                                )
                            }
                            SettingsRow::NotesExport => {
                                self.settings.sub_view = SettingsSubView::LoadingDestinations;
                                self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                (true, TuiAction::Settings(SettingsCommand::ListDestinations))
                            }
                            SettingsRow::NotesReview => {
                                if self.settings_status.notes_review {
                                    let menu = ReviewMenuState::for_export(
                                        &self.settings_status.notes_export,
                                    );
                                    self.settings.sub_view = SettingsSubView::ReviewMenu(menu);
                                    (true, TuiAction::None)
                                } else {
                                    let needs_notion_db = matches!(
                                        &self.settings_status.notes_export,
                                        NotesExport::Notion { review_db, .. }
                                            if review_db
                                                .as_deref()
                                                .map(str::trim)
                                                .is_none_or(str::is_empty)
                                    );
                                    if needs_notion_db {
                                        self.settings.sub_view =
                                            SettingsSubView::LoadingReviewDatabases {
                                                enable_after_select: true,
                                            };
                                        self.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
                                        (
                                            true,
                                            TuiAction::Settings(
                                                SettingsCommand::ListReviewDatabases,
                                            ),
                                        )
                                    } else {
                                        (
                                            true,
                                            TuiAction::Settings(SettingsCommand::SetReview(true)),
                                        )
                                    }
                                }
                            }
                        }
                    }
                    _ => (false, TuiAction::None),
                }
            }
        }
    }
}
