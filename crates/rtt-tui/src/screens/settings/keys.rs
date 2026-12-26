//! Settings screen keymap tables, hint candidates, and keyboard action dispatcher.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use rtt_core::{Lang, ModelPurpose, NotesExport};
use rtt_session_core::{KeyOrigin, SessionCommand, SettingsCommand};

use crate::keymap::{
    self, Action, Binding, BindingId, HintCandidates, HintItem, KeyContext, KeyMatch, ModMatch,
};
use crate::screens::settings::{
    DestinationPickerAction, KeyInputAction, KeyInputState, ModelPickerAction,
    ReviewDbPickerAction, ReviewMenuAction, ReviewMenuState, SettingsDropdownAction,
    SettingsDropdownState, SettingsRow, SettingsSubView,
};
use crate::state::{AlertLine, TuiAction, TuiState, SPINNER_TICK_INTERVAL};

/// Semantic actions performed by the Settings screen and its sub-views (`screens-plan` 4.2 A-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsAction {
    CoachPrevTab,
    CoachNextTab,
    CoachFilter,
    CoachTools,
    CoachRefresh,
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    First,
    Last,
    PrevValue,
    NextValue,
    Confirm,
    Cancel,
    DeleteKey,
    ClearInput,
    Backspace,
}

/// Settings screen and sub-view binding identifiers (`screens-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsBinding {
    // Overview
    OverviewUp,
    OverviewDown,
    OverviewPrevLang,
    OverviewNextLang,
    OverviewChange,
    OverviewDeleteKey,
    OverviewDismiss,

    // KeyInput
    KeyInputCancel,
    KeyInputClear,
    KeyInputBackspace,
    KeyInputPrevProvider,
    KeyInputNextProvider,
    KeyInputFocusUp,
    KeyInputFocusDown,
    KeyInputConfirm,

    // ModelPicker
    ModelPickerClose,
    ModelPickerClear,
    ModelPickerUp,
    ModelPickerDown,
    ModelPickerPageUp,
    ModelPickerPageDown,
    ModelPickerFirst,
    ModelPickerLast,
    ModelPickerBackspace,
    ModelPickerConfirm,

    // DestinationPicker
    DestinationClose,
    DestinationUp,
    DestinationDown,
    DestinationPageUp,
    DestinationPageDown,
    DestinationFirst,
    DestinationLast,
    DestinationConfirm,

    // ReviewMenu
    ReviewMenuClose,
    ReviewMenuUp,
    ReviewMenuDown,
    ReviewMenuPageUp,
    ReviewMenuPageDown,
    ReviewMenuFirst,
    ReviewMenuLast,
    ReviewMenuConfirm,

    // ReviewDbPicker
    ReviewDbClose,
    ReviewDbUp,
    ReviewDbDown,
    ReviewDbPageUp,
    ReviewDbPageDown,
    ReviewDbFirst,
    ReviewDbLast,
    ReviewDbConfirm,

    // Dropdown (Provider, Caption language, Translate to, Live notes)
    CoachPrevTab,
    CoachNextTab,
    CoachFilter,
    CoachTools,
    CoachRefresh,
    DropdownClose,
    DropdownUp,
    DropdownDown,
    DropdownPageUp,
    DropdownPageDown,
    DropdownFirst,
    DropdownLast,
    DropdownConfirm,
}

const B_OVERVIEW_UP: BindingId = BindingId::Settings(SettingsBinding::OverviewUp);
const B_OVERVIEW_DOWN: BindingId = BindingId::Settings(SettingsBinding::OverviewDown);
const B_OVERVIEW_CHANGE: BindingId = BindingId::Settings(SettingsBinding::OverviewChange);
const B_OVERVIEW_DELETE_KEY: BindingId = BindingId::Settings(SettingsBinding::OverviewDeleteKey);
const B_OVERVIEW_DISMISS: BindingId = BindingId::Settings(SettingsBinding::OverviewDismiss);

const B_DROPDOWN_UP: BindingId = BindingId::Settings(SettingsBinding::DropdownUp);
const B_DROPDOWN_DOWN: BindingId = BindingId::Settings(SettingsBinding::DropdownDown);
const B_DROPDOWN_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::DropdownConfirm);
const B_DROPDOWN_CLOSE: BindingId = BindingId::Settings(SettingsBinding::DropdownClose);

const B_KEY_INPUT_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::KeyInputConfirm);
const B_KEY_INPUT_PREV_PROVIDER: BindingId =
    BindingId::Settings(SettingsBinding::KeyInputPrevProvider);
const B_KEY_INPUT_NEXT_PROVIDER: BindingId =
    BindingId::Settings(SettingsBinding::KeyInputNextProvider);
const B_KEY_INPUT_CANCEL: BindingId = BindingId::Settings(SettingsBinding::KeyInputCancel);

const B_MODEL_PICKER_UP: BindingId = BindingId::Settings(SettingsBinding::ModelPickerUp);
const B_MODEL_PICKER_DOWN: BindingId = BindingId::Settings(SettingsBinding::ModelPickerDown);
const B_MODEL_PICKER_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::ModelPickerConfirm);
const B_MODEL_PICKER_CLOSE: BindingId = BindingId::Settings(SettingsBinding::ModelPickerClose);

const B_DEST_UP: BindingId = BindingId::Settings(SettingsBinding::DestinationUp);
const B_DEST_DOWN: BindingId = BindingId::Settings(SettingsBinding::DestinationDown);
const B_DEST_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::DestinationConfirm);
const B_DEST_CLOSE: BindingId = BindingId::Settings(SettingsBinding::DestinationClose);

const B_REVIEW_MENU_UP: BindingId = BindingId::Settings(SettingsBinding::ReviewMenuUp);
const B_REVIEW_MENU_DOWN: BindingId = BindingId::Settings(SettingsBinding::ReviewMenuDown);
const B_REVIEW_MENU_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::ReviewMenuConfirm);
const B_REVIEW_MENU_CLOSE: BindingId = BindingId::Settings(SettingsBinding::ReviewMenuClose);

const B_REVIEW_DB_UP: BindingId = BindingId::Settings(SettingsBinding::ReviewDbUp);
const B_REVIEW_DB_DOWN: BindingId = BindingId::Settings(SettingsBinding::ReviewDbDown);
const B_REVIEW_DB_CONFIRM: BindingId = BindingId::Settings(SettingsBinding::ReviewDbConfirm);
const B_REVIEW_DB_CLOSE: BindingId = BindingId::Settings(SettingsBinding::ReviewDbClose);

const SETTINGS_OVERVIEW_BINDINGS: &[Binding] = &[
    Binding {
        id: B_OVERVIEW_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_OVERVIEW_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::OverviewPrevLang),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PrevValue),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::OverviewNextLang),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::NextValue),
    },
    Binding {
        id: B_OVERVIEW_CHANGE,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Change",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
    Binding {
        id: B_OVERVIEW_DELETE_KEY,
        keys: &[KeyMatch::new(KeyCode::Delete, ModMatch::NoCtrlAlt)],
        hint_key: "Del",
        hint_label: " Delete key",
        clickable: true,
        action: Action::Settings(SettingsAction::DeleteKey),
    },
    Binding {
        id: B_OVERVIEW_DISMISS,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::NoCtrlAlt)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
];

const SETTINGS_KEY_INPUT_BINDINGS: &[Binding] = &[
    Binding {
        id: B_KEY_INPUT_CANCEL,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Cancel",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::KeyInputClear),
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::Settings(SettingsAction::ClearInput),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::KeyInputBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Backspace),
    },
    Binding {
        id: B_KEY_INPUT_PREV_PROVIDER,
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PrevValue),
    },
    Binding {
        id: B_KEY_INPUT_NEXT_PROVIDER,
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::NextValue),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::KeyInputFocusUp),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::KeyInputFocusDown),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: B_KEY_INPUT_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_MODEL_PICKER_BINDINGS: &[Binding] = &[
    Binding {
        id: B_MODEL_PICKER_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerClear),
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::Settings(SettingsAction::ClearInput),
    },
    Binding {
        id: B_MODEL_PICKER_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_MODEL_PICKER_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::First),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Last),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ModelPickerBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Backspace),
    },
    Binding {
        id: B_MODEL_PICKER_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Test and select",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_DESTINATION_PICKER_BINDINGS: &[Binding] = &[
    Binding {
        id: B_DEST_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: B_DEST_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_DEST_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DestinationPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DestinationPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DestinationFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::First),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DestinationLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Last),
    },
    Binding {
        id: B_DEST_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_REVIEW_MENU_BINDINGS: &[Binding] = &[
    Binding {
        id: B_REVIEW_MENU_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: B_REVIEW_MENU_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_REVIEW_MENU_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewMenuPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewMenuPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewMenuFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::First),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewMenuLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Last),
    },
    Binding {
        id: B_REVIEW_MENU_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_REVIEW_DB_PICKER_BINDINGS: &[Binding] = &[
    Binding {
        id: B_REVIEW_DB_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: B_REVIEW_DB_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_REVIEW_DB_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewDbPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewDbPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewDbFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::First),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::ReviewDbLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Last),
    },
    Binding {
        id: B_REVIEW_DB_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_DROPDOWN_BINDINGS: &[Binding] = &[
    Binding {
        id: BindingId::Settings(SettingsBinding::CoachPrevTab),
        keys: &[
            KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::BackTab, ModMatch::Any),
            KeyMatch::new(KeyCode::Tab, ModMatch::ShiftNoCtrlAlt),
        ],
        hint_key: "←",
        hint_label: " Previous tab",
        clickable: true,
        action: Action::Settings(SettingsAction::CoachPrevTab),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::CoachNextTab),
        keys: &[
            KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Tab, ModMatch::NoCtrlAltNoShift),
        ],
        hint_key: "→",
        hint_label: " Next tab",
        clickable: true,
        action: Action::Settings(SettingsAction::CoachNextTab),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::CoachFilter),
        keys: &[KeyMatch::new(KeyCode::Char('/'), ModMatch::NoCtrlAlt)],
        hint_key: "/",
        hint_label: " Filter",
        clickable: true,
        action: Action::Settings(SettingsAction::CoachFilter),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::CoachRefresh),
        keys: &[
            KeyMatch::new(KeyCode::Char('r'), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('ㄱ'), ModMatch::NoCtrlAlt), // hangul-ok: Korean keyboard alias
        ],
        hint_key: "r",
        hint_label: " Refresh",
        clickable: true,
        action: Action::Settings(SettingsAction::CoachRefresh),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::CoachTools),
        keys: &[
            KeyMatch::new(KeyCode::Char('t'), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('ㅅ'), ModMatch::NoCtrlAlt), // hangul-ok: Korean keyboard alias
        ],
        hint_key: "t",
        hint_label: " Tools",
        clickable: true,
        action: Action::Settings(SettingsAction::CoachTools),
    },
    Binding {
        id: B_DROPDOWN_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Settings(SettingsAction::Cancel),
    },
    Binding {
        id: B_DROPDOWN_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveUp),
    },
    Binding {
        id: B_DROPDOWN_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::MoveDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DropdownPageUp),
        keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::NoCtrlAlt)],
        hint_key: "PgUp",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageUp),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DropdownPageDown),
        keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::NoCtrlAlt)],
        hint_key: "PgDn",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::PageDown),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DropdownFirst),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::First),
    },
    Binding {
        id: BindingId::Settings(SettingsBinding::DropdownLast),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: true,
        action: Action::Settings(SettingsAction::Last),
    },
    Binding {
        id: B_DROPDOWN_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " OK",
        clickable: true,
        action: Action::Settings(SettingsAction::Confirm),
    },
];

const SETTINGS_OVERVIEW_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_OVERVIEW_UP),
        HintItem::KeyOnly(B_OVERVIEW_DOWN),
        HintItem::Text(" Move"),
        HintItem::Sep,
        HintItem::Full(B_OVERVIEW_CHANGE),
        HintItem::Sep,
        HintItem::Full(B_OVERVIEW_DELETE_KEY),
        HintItem::Sep,
        HintItem::Full(B_OVERVIEW_DISMISS),
    ],
    &[
        HintItem::KeyOnly(B_OVERVIEW_UP),
        HintItem::KeyOnly(B_OVERVIEW_DOWN),
        HintItem::Text(" Move"),
        HintItem::Sep,
        HintItem::Full(B_OVERVIEW_CHANGE),
        HintItem::Sep,
        HintItem::Full(B_OVERVIEW_DISMISS),
    ],
    &[
        HintItem::KeyOnly(B_OVERVIEW_CHANGE),
        HintItem::Sep,
        HintItem::KeyOnly(B_OVERVIEW_DISMISS),
    ],
];

const SETTINGS_KEY_INPUT_HINTS: HintCandidates = &[&[
    HintItem::Full(B_KEY_INPUT_CONFIRM),
    HintItem::Text("   "),
    HintItem::KeyOnly(B_KEY_INPUT_PREV_PROVIDER),
    HintItem::KeyOnly(B_KEY_INPUT_NEXT_PROVIDER),
    HintItem::Text(" Provider   "),
    HintItem::Full(B_KEY_INPUT_CANCEL),
]];

/// Hints for the Soniox key input, which shares the `SettingsKeyInput` bindings but has no provider.
pub(crate) const SONIOX_KEY_INPUT_HINTS: &[HintItem] = &[
    HintItem::Full(B_KEY_INPUT_CONFIRM),
    HintItem::Text("   "),
    HintItem::Full(B_KEY_INPUT_CANCEL),
];

const SETTINGS_MODEL_PICKER_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_MODEL_PICKER_UP),
        HintItem::KeyOnly(B_MODEL_PICKER_DOWN),
        HintItem::Text(" Select   "),
        HintItem::Full(B_MODEL_PICKER_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_MODEL_PICKER_CLOSE),
    ],
    &[
        HintItem::Full(B_MODEL_PICKER_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_MODEL_PICKER_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_MODEL_PICKER_CONFIRM),
        HintItem::Sep,
        HintItem::KeyOnly(B_MODEL_PICKER_CLOSE),
    ],
];

const SETTINGS_DESTINATION_PICKER_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_DEST_UP),
        HintItem::KeyOnly(B_DEST_DOWN),
        HintItem::Text(" Select   "),
        HintItem::Full(B_DEST_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_DEST_CLOSE),
    ],
    &[
        HintItem::Full(B_DEST_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_DEST_CLOSE),
    ],
];

const SETTINGS_REVIEW_MENU_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_REVIEW_MENU_UP),
        HintItem::KeyOnly(B_REVIEW_MENU_DOWN),
        HintItem::Text(" Select   "),
        HintItem::Full(B_REVIEW_MENU_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_REVIEW_MENU_CLOSE),
    ],
    &[
        HintItem::Full(B_REVIEW_MENU_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_REVIEW_MENU_CLOSE),
    ],
];

const SETTINGS_REVIEW_DB_PICKER_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_REVIEW_DB_UP),
        HintItem::KeyOnly(B_REVIEW_DB_DOWN),
        HintItem::Text(" Select   "),
        HintItem::Full(B_REVIEW_DB_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_REVIEW_DB_CLOSE),
    ],
    &[
        HintItem::Full(B_REVIEW_DB_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_REVIEW_DB_CLOSE),
    ],
];

const SETTINGS_DROPDOWN_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_DROPDOWN_UP),
        HintItem::KeyOnly(B_DROPDOWN_DOWN),
        HintItem::Text(" Select   "),
        HintItem::Full(B_DROPDOWN_CONFIRM),
        HintItem::Text("   "),
        HintItem::Full(B_DROPDOWN_CLOSE),
    ],
    &[
        HintItem::Full(B_DROPDOWN_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_DROPDOWN_CLOSE),
    ],
];

/// Returns Settings bindings for `ctx` (`screens-plan` 4.1 K-2).
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::SettingsOverview => SETTINGS_OVERVIEW_BINDINGS,
        KeyContext::SettingsKeyInput => SETTINGS_KEY_INPUT_BINDINGS,
        KeyContext::SettingsModelPicker => SETTINGS_MODEL_PICKER_BINDINGS,
        KeyContext::SettingsDestinationPicker => SETTINGS_DESTINATION_PICKER_BINDINGS,
        KeyContext::SettingsReviewMenu => SETTINGS_REVIEW_MENU_BINDINGS,
        KeyContext::SettingsReviewDbPicker => SETTINGS_REVIEW_DB_PICKER_BINDINGS,
        KeyContext::LiveCoachPanel | KeyContext::SettingsDropdown => SETTINGS_DROPDOWN_BINDINGS,
        _ => &[],
    }
}

/// Returns Settings hint candidates for `ctx` (`screens-plan` 4.1 K-2).
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, _inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::SettingsOverview => SETTINGS_OVERVIEW_HINTS,
        KeyContext::SettingsKeyInput => SETTINGS_KEY_INPUT_HINTS,
        KeyContext::SettingsModelPicker => SETTINGS_MODEL_PICKER_HINTS,
        KeyContext::SettingsDestinationPicker => SETTINGS_DESTINATION_PICKER_HINTS,
        KeyContext::SettingsReviewMenu => SETTINGS_REVIEW_MENU_HINTS,
        KeyContext::SettingsReviewDbPicker => SETTINGS_REVIEW_DB_PICKER_HINTS,
        KeyContext::LiveCoachPanel | KeyContext::SettingsDropdown => SETTINGS_DROPDOWN_HINTS,
        _ => &[],
    }
}

/// Performs a Settings-screen [`Action`] on `state` (`screens-plan` 4.2 A-1).
pub(crate) fn perform(state: &mut TuiState, action: Action, now: Instant) -> (bool, TuiAction) {
    let Action::Settings(action) = action else {
        return (false, TuiAction::None);
    };

    match &state.settings.sub_view {
        SettingsSubView::KeyInput(_) => perform_key_input(state, action, now),
        SettingsSubView::SonioxKeyInput(_) => perform_soniox_key_input(state, action),
        SettingsSubView::LoadingModels { .. }
        | SettingsSubView::LoadingDestinations
        | SettingsSubView::LoadingReviewDatabases { .. } => perform_loading_cancel(state, action),
        SettingsSubView::DestinationPicker(_) => perform_destination_picker(state, action),
        SettingsSubView::ReviewMenu(_) => perform_review_menu(state, action, now),
        SettingsSubView::ReviewDbPicker(_) => perform_review_db_picker(state, action),
        SettingsSubView::ModelPicker(_) => perform_model_picker(state, action, now),
        SettingsSubView::CoachPicker(_) => state.perform_coach(action),
        SettingsSubView::Dropdown(_) => perform_dropdown(state, action),
        SettingsSubView::Overview => perform_overview(state, action, now),
    }
}

impl TuiState {
    pub(crate) fn handle_settings_key(&mut self, key: KeyEvent, now: Instant) -> (bool, TuiAction) {
        if matches!(self.settings.sub_view, SettingsSubView::CoachPicker(_)) {
            return self.handle_coach_key(key);
        }
        let ctx = self.active_key_context();
        if let Some(binding) = keymap::lookup(ctx, &key) {
            return perform(self, binding.action, now);
        }

        // K-4: free-text character typing stays in code for text inputs and model filter.
        match &mut self.settings.sub_view {
            SettingsSubView::KeyInput(input) => {
                let (changed, _) = input.handle_char_key(key);
                (changed, TuiAction::None)
            }
            SettingsSubView::SonioxKeyInput(input) => (input.handle_char_key(key), TuiAction::None),
            SettingsSubView::ModelPicker(picker) => {
                let (changed, _) = picker.handle_char_key(key);
                (changed, TuiAction::None)
            }
            _ => (false, TuiAction::None),
        }
    }
}

fn perform_key_input(
    state: &mut TuiState,
    action: SettingsAction,
    now: Instant,
) -> (bool, TuiAction) {
    let SettingsSubView::KeyInput(input) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    let was_busy = input.is_busy();
    let (changed, outcome) = input.perform_action(action);
    match outcome {
        KeyInputAction::None => (changed, TuiAction::None),
        KeyInputAction::Submit(cmd) => {
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            (true, TuiAction::Settings(cmd))
        }
        KeyInputAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            if !state.live.reply_generating {
                state.next_spinner_tick = None;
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

fn perform_soniox_key_input(state: &mut TuiState, action: SettingsAction) -> (bool, TuiAction) {
    let SettingsSubView::SonioxKeyInput(input) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    match action {
        SettingsAction::Confirm => {
            let Some(key) = input.submit() else {
                return (true, TuiAction::None);
            };
            state.settings.sub_view = SettingsSubView::Overview;
            (
                true,
                TuiAction::Settings(SettingsCommand::SetSonioxKey(key)),
            )
        }
        SettingsAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::None)
        }
        SettingsAction::Backspace | SettingsAction::ClearInput => {
            (input.perform_edit(action), TuiAction::None)
        }
        _ => (false, TuiAction::None),
    }
}

fn perform_loading_cancel(state: &mut TuiState, action: SettingsAction) -> (bool, TuiAction) {
    if action == SettingsAction::Cancel {
        state.settings.sub_view = SettingsSubView::Overview;
        if !state.live.reply_generating {
            state.next_spinner_tick = None;
        }
        return (true, TuiAction::Settings(SettingsCommand::Cancel));
    }
    (false, TuiAction::None)
}

fn perform_destination_picker(state: &mut TuiState, action: SettingsAction) -> (bool, TuiAction) {
    let SettingsSubView::DestinationPicker(picker) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    let (changed, outcome) = picker.perform_action(action);
    match outcome {
        DestinationPickerAction::None => (changed, TuiAction::None),
        DestinationPickerAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::None)
        }
        DestinationPickerAction::Select(export) => {
            state.settings.sub_view = SettingsSubView::Overview;
            (
                true,
                TuiAction::Settings(SettingsCommand::SetExport(export)),
            )
        }
    }
}

fn perform_review_menu(
    state: &mut TuiState,
    action: SettingsAction,
    now: Instant,
) -> (bool, TuiAction) {
    let SettingsSubView::ReviewMenu(menu) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    let (changed, outcome) = menu.perform_action(action);
    match outcome {
        ReviewMenuAction::None => (changed, TuiAction::None),
        ReviewMenuAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::None)
        }
        ReviewMenuAction::CheckNow => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::Settings(SettingsCommand::CheckReviews))
        }
        ReviewMenuAction::SelectDatabase => {
            state.settings.sub_view = SettingsSubView::LoadingReviewDatabases {
                enable_after_select: false,
            };
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            (
                true,
                TuiAction::Settings(SettingsCommand::ListReviewDatabases),
            )
        }
        ReviewMenuAction::TurnOff => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::Settings(SettingsCommand::SetReview(false)))
        }
    }
}

fn perform_review_db_picker(state: &mut TuiState, action: SettingsAction) -> (bool, TuiAction) {
    let SettingsSubView::ReviewDbPicker(picker) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    let (changed, outcome) = picker.perform_action(action);
    match outcome {
        ReviewDbPickerAction::None => (changed, TuiAction::None),
        ReviewDbPickerAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::None)
        }
        ReviewDbPickerAction::Select {
            id,
            title,
            enable_after_select,
        } => {
            state.settings.sub_view = SettingsSubView::Overview;
            state.settings.pending_enable_review = enable_after_select;
            (
                true,
                TuiAction::Settings(SettingsCommand::SetReviewDatabase { id, title }),
            )
        }
    }
}

fn perform_model_picker(
    state: &mut TuiState,
    action: SettingsAction,
    now: Instant,
) -> (bool, TuiAction) {
    let SettingsSubView::ModelPicker(picker) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    let (changed, outcome) = picker.perform_action(action);
    match outcome {
        ModelPickerAction::None => (changed, TuiAction::None),
        ModelPickerAction::Send(cmd) => {
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            (true, TuiAction::Settings(cmd))
        }
        ModelPickerAction::Cancel => {
            state.settings.sub_view = SettingsSubView::Overview;
            if !state.live.reply_generating {
                state.next_spinner_tick = None;
            }
            (true, TuiAction::Settings(SettingsCommand::Cancel))
        }
    }
}

fn perform_dropdown(state: &mut TuiState, action: SettingsAction) -> (bool, TuiAction) {
    let SettingsSubView::Dropdown(dropdown) = &mut state.settings.sub_view else {
        return (false, TuiAction::None);
    };
    use SettingsAction::*;
    if matches!(
        action,
        CoachPrevTab | CoachNextTab | CoachFilter | CoachTools | CoachRefresh
    ) {
        return (false, TuiAction::None);
    }
    let (changed, outcome) = dropdown.perform_action(action);
    match outcome {
        SettingsDropdownAction::None => (changed, TuiAction::None),
        SettingsDropdownAction::Cancel | SettingsDropdownAction::ConfirmUnchanged => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::None)
        }
        SettingsDropdownAction::SelectProvider(provider) => {
            state.settings.sub_view =
                SettingsSubView::KeyInput(KeyInputState::with_provider(provider));
            (true, TuiAction::None)
        }
        SettingsDropdownAction::SelectCaptionLocale(loc) => {
            state.settings.sub_view = SettingsSubView::Overview;
            (
                true,
                TuiAction::Session(SessionCommand::SetCaptionLocale(loc)),
            )
        }
        SettingsDropdownAction::SelectTargetLang(lang) => {
            state.settings.sub_view = SettingsSubView::Overview;
            (true, TuiAction::Session(SessionCommand::SetTarget(lang)))
        }
        SettingsDropdownAction::SelectTranslateMe(enabled) => {
            state.settings.sub_view = SettingsSubView::Overview;
            (
                true,
                TuiAction::Session(SessionCommand::SetTranslateMe(enabled)),
            )
        }
        SettingsDropdownAction::SelectLiveNotes(enabled) => {
            state.settings.sub_view = SettingsSubView::Overview;
            (
                true,
                TuiAction::Settings(SettingsCommand::SetNotesEnabled(enabled)),
            )
        }
    }
}

fn perform_overview(
    state: &mut TuiState,
    action: SettingsAction,
    now: Instant,
) -> (bool, TuiAction) {
    match action {
        SettingsAction::MoveUp => step_overview_row(state, -1),
        SettingsAction::MoveDown => step_overview_row(state, 1),
        SettingsAction::Cancel => {
            let cmd = state.close_settings();
            (true, cmd.map_or(TuiAction::None, TuiAction::Settings))
        }
        SettingsAction::DeleteKey => {
            let status = &state.settings_status;
            let has_key = if state.settings.selected_row == SettingsRow::SonioxKey {
                // A key from the environment cannot be deleted here.
                matches!(&status.soniox_key, Some(hint) if hint.origin == KeyOrigin::Stored)
            } else {
                status.key.is_some()
            };
            let (changed, cmd) = state.settings.press_delete_key(has_key, now);
            match cmd {
                Some(c) => (changed, TuiAction::Settings(c)),
                None => (changed, TuiAction::None),
            }
        }
        SettingsAction::PrevValue => cycle_overview_language(state, false),
        SettingsAction::NextValue => cycle_overview_language(state, true),
        SettingsAction::Confirm => activate_overview_row(state, now),
        _ => (false, TuiAction::None),
    }
}

fn step_overview_row(state: &mut TuiState, delta: isize) -> (bool, TuiAction) {
    let next = state.settings.selected_row.step(delta);
    let cleared = state.settings.pending_key_remove.take().is_some();
    let moved = next != state.settings.selected_row;
    let was_pinned = state.settings.overview_scroll_pinned;
    state.settings.overview_scroll_pinned = false;
    state.settings.selected_row = next;
    if moved {
        state.settings.alert = None;
    }
    (moved || cleared || was_pinned, TuiAction::None)
}

fn cycle_overview_language(state: &mut TuiState, forward: bool) -> (bool, TuiAction) {
    match state.settings.selected_row {
        SettingsRow::CaptionLocale if state.settings.running_engine.is_streaming() => {
            (false, TuiAction::None)
        }
        SettingsRow::CaptionLocale => {
            let installed = &state.language_status.installed;
            if installed.len() <= 1 {
                return (false, TuiAction::None);
            }
            let cur = state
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
                TuiAction::Session(SessionCommand::SetCaptionLocale(installed[next])),
            )
        }
        SettingsRow::TargetLang => {
            let cur = Lang::ALL
                .iter()
                .position(|&l| l == state.language_status.target)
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
        SettingsRow::TranslateMe => (
            true,
            TuiAction::Session(SessionCommand::SetTranslateMe(!state.translate_me())),
        ),
        SettingsRow::CaptionEngine => {
            state.settings.cycle_caption_engine();
            (true, TuiAction::None)
        }
        SettingsRow::SpeakerVoices => (state.toggle_speaker_voices(), TuiAction::None),
        SettingsRow::MicMode => {
            let next = state.mic_mode().next();
            // One step back in the four-mode cycle is three steps forward.
            let mode = if forward { next } else { next.next().next() };
            (true, TuiAction::Session(SessionCommand::SetMic(mode)))
        }
        SettingsRow::SonioxTranslate => {
            let native = !state.settings_status.soniox_native_translate;
            (
                true,
                TuiAction::Settings(SettingsCommand::SetSonioxNativeTranslate(native)),
            )
        }
        _ => (false, TuiAction::None),
    }
}

fn activate_overview_row(state: &mut TuiState, now: Instant) -> (bool, TuiAction) {
    state.settings.pending_key_remove = None;
    state.settings.alert = None;
    match state.settings.selected_row {
        SettingsRow::Provider => {
            state.settings.sub_view = SettingsSubView::Dropdown(SettingsDropdownState::provider(
                state.settings_status.provider,
            ));
            (true, TuiAction::None)
        }
        SettingsRow::Key => {
            state.settings.sub_view = SettingsSubView::KeyInput(KeyInputState::new());
            (true, TuiAction::None)
        }
        SettingsRow::ReplyCoach => state.open_coach(now),
        SettingsRow::TranslateModel | SettingsRow::ReplyModel | SettingsRow::NotesModel => {
            if state.settings_status.key.is_none() {
                state.settings.alert = Some(AlertLine {
                    text: "Set an API key first.".to_string(),
                    is_error: false,
                    is_raw: false,
                });
                return (true, TuiAction::None);
            }
            let purpose = match state.settings.selected_row {
                SettingsRow::TranslateModel => ModelPurpose::Translate,
                SettingsRow::ReplyModel => ModelPurpose::Reply,
                _ => ModelPurpose::Notes,
            };
            state.settings.sub_view = SettingsSubView::LoadingModels { purpose };
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            (true, TuiAction::Settings(SettingsCommand::Refresh))
        }
        SettingsRow::CaptionLocale if state.settings.running_engine.is_streaming() => {
            (false, TuiAction::None)
        }
        SettingsRow::CaptionLocale => {
            let cur = state.current_caption_locale();
            state.settings.sub_view = SettingsSubView::Dropdown(
                SettingsDropdownState::caption_locale(&state.language_status, cur),
            );
            (true, TuiAction::None)
        }
        SettingsRow::TargetLang => {
            state.settings.sub_view = SettingsSubView::Dropdown(
                SettingsDropdownState::target_lang(state.language_status.target),
            );
            (true, TuiAction::None)
        }
        SettingsRow::TranslateMe => {
            state.settings.sub_view = SettingsSubView::Dropdown(
                SettingsDropdownState::translate_me(state.translate_me()),
            );
            (true, TuiAction::None)
        }
        SettingsRow::CaptionEngine => {
            state.settings.cycle_caption_engine();
            (true, TuiAction::None)
        }
        SettingsRow::SpeakerVoices => (state.toggle_speaker_voices(), TuiAction::None),
        SettingsRow::MicMode | SettingsRow::SonioxTranslate => cycle_overview_language(state, true),
        SettingsRow::SonioxKey => {
            state.settings.sub_view = SettingsSubView::SonioxKeyInput(Default::default());
            (true, TuiAction::None)
        }
        SettingsRow::NotesEnabled => {
            state.settings.sub_view = SettingsSubView::Dropdown(SettingsDropdownState::live_notes(
                state.settings_status.notes_enabled,
            ));
            (true, TuiAction::None)
        }
        SettingsRow::NotesExport => {
            state.settings.sub_view = SettingsSubView::LoadingDestinations;
            state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
            (true, TuiAction::Settings(SettingsCommand::ListDestinations))
        }
        SettingsRow::NotesReview => activate_notes_review_row(state, now),
    }
}

fn activate_notes_review_row(state: &mut TuiState, now: Instant) -> (bool, TuiAction) {
    if state.settings_status.notes_review {
        let menu = ReviewMenuState::for_export(&state.settings_status.notes_export);
        state.settings.sub_view = SettingsSubView::ReviewMenu(menu);
        return (true, TuiAction::None);
    }
    let needs_notion_db = matches!(
        &state.settings_status.notes_export,
        NotesExport::Notion { review_db, .. }
            if review_db
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
    );
    if needs_notion_db {
        state.settings.sub_view = SettingsSubView::LoadingReviewDatabases {
            enable_after_select: true,
        };
        state.next_spinner_tick = Some(now + SPINNER_TICK_INTERVAL);
        (
            true,
            TuiAction::Settings(SettingsCommand::ListReviewDatabases),
        )
    } else {
        (true, TuiAction::Settings(SettingsCommand::SetReview(true)))
    }
}
