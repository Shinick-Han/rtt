//! Live tab and F10 language panel keymap bindings, hint candidates, and action performer.

use std::time::Instant;

use ratatui::crossterm::event::KeyCode;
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
    SavePanel,
    RangeSummary,
    Reply,
    RetryReply,
    ReplyCopy1,
    ReplyCopy2,
    ReplyCopy3,
    CloseReply,
    Coach,
    CancelReply,
    NotesPane,
    Memo,
    Pin,
    Say,
    FocusTranslation,
    FocusNotes,
    ScrollLineUp,
    ScrollPageUp,
    ScrollLineDown,
    ScrollPageDown,
    Home,
    End,
    SaySubmit,
    SayExit,
    SayCursorLeft,
    SayCursorRight,
    SayCursorHome,
    SayCursorEnd,
    SayBackspace,
    SayDelete,
    SayClearLine,
    SayScrollUp,
    SayScrollDown,
    MemoSubmit,
    MemoCancel,
    MemoCursorLeft,
    MemoCursorRight,
    MemoCursorHome,
    MemoCursorEnd,
    MemoBackspace,
    MemoDelete,
    MemoClearLine,
    Speakers,
    SpeakerPrev,
    SpeakerNext,
    LangClose,
    LangPrevRow,
    LangNextRow,
    LangPrevValue,
    LangNextValue,
    LangApply,
    SaveClose,
    SavePrevRow,
    SaveNextRow,
    SaveConfirm,
}

const B_COACH: BindingId = BindingId::Live(LiveBinding::Coach);
const B_CANCEL_REPLY: BindingId = BindingId::Live(LiveBinding::CancelReply);
const BINDING_COACH: Binding = Binding {
    id: B_COACH,
    keys: &[
        KeyMatch::new(KeyCode::F(6), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('c'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('C'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('ㅊ'), ModMatch::NoCtrlAlt), // hangul-ok: Korean keyboard alias
    ],
    hint_key: "F6",
    hint_label: " Coach",
    clickable: true,
    action: Action::OpenCoach,
};
const B_ENTER_REPLY: BindingId = BindingId::Live(LiveBinding::Reply);
const B_RETRY_REPLY: BindingId = BindingId::Live(LiveBinding::RetryReply);
const B_REPLY_COPY: BindingId = BindingId::Live(LiveBinding::ReplyCopy1);
const B_CLOSE_REPLY: BindingId = BindingId::Live(LiveBinding::CloseReply);
const B_F10_LANG: BindingId = BindingId::Live(LiveBinding::LangPanel);
const B_CTRL_L_CLEAR: BindingId = BindingId::Live(LiveBinding::Clear);
const B_CTRL_S_SAVE: BindingId = BindingId::Live(LiveBinding::SavePanel);
const B_RANGE_SUMMARY: BindingId = BindingId::Live(LiveBinding::RangeSummary);
const B_N_NOTES: BindingId = BindingId::Live(LiveBinding::NotesPane);
const B_M_MEMO: BindingId = BindingId::Live(LiveBinding::Memo);
const B_K_PIN: BindingId = BindingId::Live(LiveBinding::Pin);
const B_I_SAY: BindingId = BindingId::Live(LiveBinding::Say);
const B_SAY_SUBMIT: BindingId = BindingId::Live(LiveBinding::SaySubmit);
const B_SAY_EXIT: BindingId = BindingId::Live(LiveBinding::SayExit);
const B_SAY_CLEAR_LINE: BindingId = BindingId::Live(LiveBinding::SayClearLine);
const B_SAY_SCROLL_UP: BindingId = BindingId::Live(LiveBinding::SayScrollUp);
const B_SAY_SCROLL_DOWN: BindingId = BindingId::Live(LiveBinding::SayScrollDown);
const B_MEMO_SUBMIT: BindingId = BindingId::Live(LiveBinding::MemoSubmit);
const B_MEMO_CANCEL: BindingId = BindingId::Live(LiveBinding::MemoCancel);
const B_MEMO_CLEAR_LINE: BindingId = BindingId::Live(LiveBinding::MemoClearLine);
const B_LANG_PREV_ROW: BindingId = BindingId::Live(LiveBinding::LangPrevRow);
const B_LANG_NEXT_ROW: BindingId = BindingId::Live(LiveBinding::LangNextRow);
const B_LANG_PREV_VAL: BindingId = BindingId::Live(LiveBinding::LangPrevValue);
const B_LANG_NEXT_VAL: BindingId = BindingId::Live(LiveBinding::LangNextValue);
const B_LANG_APPLY: BindingId = BindingId::Live(LiveBinding::LangApply);
const B_LANG_CLOSE: BindingId = BindingId::Live(LiveBinding::LangClose);
const B_SAVE_PREV_ROW: BindingId = BindingId::Live(LiveBinding::SavePrevRow);
const B_SAVE_NEXT_ROW: BindingId = BindingId::Live(LiveBinding::SaveNextRow);
const B_SAVE_CONFIRM: BindingId = BindingId::Live(LiveBinding::SaveConfirm);
const B_SAVE_CLOSE: BindingId = BindingId::Live(LiveBinding::SaveClose);

const B_F2_RECORD: BindingId = BindingId::Global(GlobalBinding::Record);
const B_F9_MIC: BindingId = BindingId::Global(GlobalBinding::CycleMic);
const B_TAB_NEXT: BindingId = BindingId::Global(GlobalBinding::NextTab);
const B_F8_SUMMARY: BindingId = BindingId::Global(GlobalBinding::Summary);
const B_Q_QUIT: BindingId = BindingId::Global(GlobalBinding::Quit);

/// Shared Live bindings reused across idle/record-only/reply-generating contexts.
const BINDING_CLEAR: Binding = Binding {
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
};

const BINDING_LANG_PANEL: Binding = Binding {
    id: B_F10_LANG,
    keys: &[KeyMatch::new(KeyCode::F(10), ModMatch::NoCtrlAltNoShift)],
    hint_key: "F10",
    hint_label: " Lang",
    clickable: true,
    action: Action::OpenLangPanel,
};

const BINDING_SAVE_PANEL: Binding = Binding {
    id: B_CTRL_S_SAVE,
    keys: &[
        KeyMatch::new(KeyCode::Char('s'), ModMatch::CtrlNoAlt),
        KeyMatch::new(KeyCode::Char('S'), ModMatch::CtrlNoAlt),
        // hangul-ok-begin: Korean IME key alias for Ctrl+S (keep-plan 3.4)
        KeyMatch::new(KeyCode::Char('ㄴ'), ModMatch::CtrlNoAlt),
        // hangul-ok-end
    ],
    hint_key: "Ctrl+S",
    hint_label: " Save",
    clickable: true,
    action: Action::OpenSavePanel,
};

const BINDING_RANGE_SUMMARY: Binding = Binding {
    id: B_RANGE_SUMMARY,
    keys: &[KeyMatch::new(KeyCode::F(8), ModMatch::ShiftNoCtrlAlt)],
    hint_key: "Shift+F8",
    hint_label: " Summarize",
    clickable: true,
    action: Action::RangeSummary,
};

const REPLY_TRIGGER_KEYS: &[KeyMatch] = &[
    KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt),
    KeyMatch::new(KeyCode::Char(' '), ModMatch::NoCtrlAlt),
    KeyMatch::new(KeyCode::Char('r'), ModMatch::NoCtrlAlt),
    KeyMatch::new(KeyCode::Char('R'), ModMatch::NoCtrlAlt),
    // hangul-ok-begin: Korean IME key alias for r (B-3)
    KeyMatch::new(KeyCode::Char('ㄱ'), ModMatch::NoCtrlAlt),
    // hangul-ok-end
];

const BINDING_NOTES_PANE: Binding = Binding {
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
};

const BINDING_MEMO: Binding = Binding {
    id: B_M_MEMO,
    keys: &[
        KeyMatch::new(KeyCode::Char('m'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('M'), ModMatch::NoCtrlAlt),
        // hangul-ok-begin: Korean IME key alias for m (annot-plan A-1)
        KeyMatch::new(KeyCode::Char('ㅡ'), ModMatch::NoCtrlAlt),
        // hangul-ok-end
    ],
    hint_key: "m",
    hint_label: " Memo",
    clickable: true,
    action: Action::Memo,
};

const BINDING_PIN: Binding = Binding {
    id: B_K_PIN,
    keys: &[
        KeyMatch::new(KeyCode::Char('k'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('K'), ModMatch::NoCtrlAlt),
        // hangul-ok-begin: Korean IME key alias for k (annot-plan A-2)
        KeyMatch::new(KeyCode::Char('ㅏ'), ModMatch::NoCtrlAlt),
        // hangul-ok-end
    ],
    hint_key: "k",
    hint_label: " Pin",
    clickable: true,
    action: Action::Pin,
};

const BINDING_SPEAKERS: Binding = Binding {
    id: BindingId::Live(LiveBinding::Speakers),
    keys: &[
        KeyMatch::new(KeyCode::Char('p'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('P'), ModMatch::NoCtrlAlt),
        // hangul-ok-begin: Korean IME key alias for p (M3)
        KeyMatch::new(KeyCode::Char('ㅔ'), ModMatch::NoCtrlAlt),
        // hangul-ok-end
    ],
    hint_key: "p",
    hint_label: " Speakers",
    clickable: true,
    action: Action::OpenSpeakerPopup,
};

const BINDING_SAY: Binding = Binding {
    id: B_I_SAY,
    keys: &[
        KeyMatch::new(KeyCode::Char('i'), ModMatch::NoCtrlAlt),
        KeyMatch::new(KeyCode::Char('I'), ModMatch::NoCtrlAlt),
        // hangul-ok-begin: Korean IME key alias for i (say-plan 3.4)
        KeyMatch::new(KeyCode::Char('ㅑ'), ModMatch::NoCtrlAlt),
        // hangul-ok-end
    ],
    hint_key: "i",
    hint_label: " Say",
    clickable: true,
    action: Action::Focus(LiveFocus::Say),
};

const BINDING_FOCUS_TRANSLATION: Binding = Binding {
    id: BindingId::Live(LiveBinding::FocusTranslation),
    keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
    hint_key: "←",
    hint_label: "",
    clickable: true,
    action: Action::Focus(LiveFocus::Translation),
};

const BINDING_FOCUS_NOTES: Binding = Binding {
    id: BindingId::Live(LiveBinding::FocusNotes),
    keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
    hint_key: "→",
    hint_label: "",
    clickable: true,
    action: Action::Focus(LiveFocus::Notes),
};

const BINDING_SCROLL_LINE_UP: Binding = Binding {
    id: BindingId::Live(LiveBinding::ScrollLineUp),
    keys: &[KeyMatch::new(KeyCode::Up, ModMatch::Any)],
    hint_key: "↑",
    hint_label: "",
    clickable: true,
    action: Action::ScrollUp(ScrollStep::Line),
};

const BINDING_SCROLL_PAGE_UP: Binding = Binding {
    id: BindingId::Live(LiveBinding::ScrollPageUp),
    keys: &[KeyMatch::new(KeyCode::PageUp, ModMatch::Any)],
    hint_key: "PgUp",
    hint_label: "",
    clickable: true,
    action: Action::ScrollUp(ScrollStep::Page),
};

const BINDING_SCROLL_LINE_DOWN: Binding = Binding {
    id: BindingId::Live(LiveBinding::ScrollLineDown),
    keys: &[KeyMatch::new(KeyCode::Down, ModMatch::Any)],
    hint_key: "↓",
    hint_label: "",
    clickable: true,
    action: Action::ScrollDown(ScrollStep::Line),
};

const BINDING_SCROLL_PAGE_DOWN: Binding = Binding {
    id: BindingId::Live(LiveBinding::ScrollPageDown),
    keys: &[KeyMatch::new(KeyCode::PageDown, ModMatch::Any)],
    hint_key: "PgDn",
    hint_label: "",
    clickable: true,
    action: Action::ScrollDown(ScrollStep::Page),
};

const BINDING_HOME: Binding = Binding {
    id: BindingId::Live(LiveBinding::Home),
    keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
    hint_key: "Home",
    hint_label: "",
    clickable: true,
    action: Action::Home,
};

const BINDING_END: Binding = Binding {
    id: BindingId::Live(LiveBinding::End),
    keys: &[KeyMatch::new(KeyCode::End, ModMatch::Any)],
    hint_key: "End",
    hint_label: "",
    clickable: true,
    action: Action::End,
};

/// Bindings active in [`KeyContext::LiveIdle`] and [`KeyContext::LiveRecordOnly`].
const LIVE_IDLE_BINDINGS: &[Binding] = &[
    BINDING_COACH,
    BINDING_CLEAR,
    BINDING_LANG_PANEL,
    BINDING_SAVE_PANEL,
    BINDING_RANGE_SUMMARY,
    Binding {
        id: B_ENTER_REPLY,
        keys: REPLY_TRIGGER_KEYS,
        hint_key: "Enter",
        hint_label: " Reply",
        clickable: true,
        action: Action::Reply,
    },
    BINDING_NOTES_PANE,
    BINDING_MEMO,
    BINDING_PIN,
    BINDING_SPEAKERS,
    BINDING_SAY,
    BINDING_FOCUS_TRANSLATION,
    BINDING_FOCUS_NOTES,
    BINDING_SCROLL_LINE_UP,
    BINDING_SCROLL_PAGE_UP,
    BINDING_SCROLL_LINE_DOWN,
    BINDING_SCROLL_PAGE_DOWN,
    BINDING_HOME,
    BINDING_END,
];

/// Bindings active in [`KeyContext::LiveReplyOpen`].
const LIVE_REPLY_OPEN_BINDINGS: &[Binding] = &[
    BINDING_COACH,
    BINDING_CLEAR,
    BINDING_LANG_PANEL,
    BINDING_SAVE_PANEL,
    BINDING_RANGE_SUMMARY,
    Binding {
        id: B_RETRY_REPLY,
        keys: REPLY_TRIGGER_KEYS,
        hint_key: "Enter",
        hint_label: " Retry",
        clickable: true,
        action: Action::Reply,
    },
    Binding {
        id: B_REPLY_COPY,
        keys: &[KeyMatch::new(KeyCode::Char('1'), ModMatch::NoCtrlAlt)],
        hint_key: "1-3",
        hint_label: " Copy",
        clickable: false,
        action: Action::Copy(0),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ReplyCopy2),
        keys: &[KeyMatch::new(KeyCode::Char('2'), ModMatch::NoCtrlAlt)],
        hint_key: "2",
        hint_label: "",
        clickable: false,
        action: Action::Copy(1),
    },
    Binding {
        id: BindingId::Live(LiveBinding::ReplyCopy3),
        keys: &[KeyMatch::new(KeyCode::Char('3'), ModMatch::NoCtrlAlt)],
        hint_key: "3",
        hint_label: "",
        clickable: false,
        action: Action::Copy(2),
    },
    BINDING_NOTES_PANE,
    BINDING_MEMO,
    BINDING_PIN,
    BINDING_SPEAKERS,
    BINDING_SAY,
    Binding {
        id: B_CLOSE_REPLY,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Close,
    },
    BINDING_SCROLL_LINE_UP,
    BINDING_SCROLL_PAGE_UP,
    BINDING_SCROLL_LINE_DOWN,
    BINDING_SCROLL_PAGE_DOWN,
    BINDING_HOME,
    BINDING_END,
];

/// Bindings active in [`KeyContext::LiveReplyGenerating`].
const LIVE_REPLY_GENERATING_BINDINGS: &[Binding] = &[
    Binding {
        id: B_CANCEL_REPLY,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Cancel",
        clickable: true,
        action: Action::CancelReply,
    },
    BINDING_CLEAR,
    BINDING_LANG_PANEL,
    BINDING_SAVE_PANEL,
    BINDING_RANGE_SUMMARY,
    BINDING_NOTES_PANE,
    BINDING_MEMO,
    BINDING_PIN,
    BINDING_SPEAKERS,
    BINDING_SAY,
    BINDING_FOCUS_TRANSLATION,
    BINDING_FOCUS_NOTES,
    BINDING_SCROLL_LINE_UP,
    BINDING_SCROLL_PAGE_UP,
    BINDING_SCROLL_LINE_DOWN,
    BINDING_SCROLL_PAGE_DOWN,
    BINDING_HOME,
    BINDING_END,
];

/// Bindings active in [`KeyContext::LiveSay`] (`say-plan` 3.4).
///
/// Plain character keys are intentionally absent so all letters, digits, and Korean IME input
/// flow into the Say input buffer outside keymap bindings.
const LIVE_SAY_BINDINGS: &[Binding] = &[
    Binding {
        id: B_SAY_SUBMIT,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Send",
        clickable: true,
        action: Action::SaySubmit,
    },
    Binding {
        id: B_SAY_EXIT,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Back",
        clickable: true,
        action: Action::Focus(LiveFocus::Translation),
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayCursorLeft),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: false,
        action: Action::SayCursorLeft,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayCursorRight),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: false,
        action: Action::SayCursorRight,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayCursorHome),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: false,
        action: Action::SayCursorHome,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayCursorEnd),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: false,
        action: Action::SayCursorEnd,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: false,
        action: Action::SayBackspace,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SayDelete),
        keys: &[KeyMatch::new(KeyCode::Delete, ModMatch::NoCtrlAlt)],
        hint_key: "Del",
        hint_label: "",
        clickable: false,
        action: Action::SayDelete,
    },
    Binding {
        id: B_SAY_CLEAR_LINE,
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
            // hangul-ok-begin: Korean IME key alias for Ctrl+U (say-plan 3.4)
            KeyMatch::new(KeyCode::Char('ㅕ'), ModMatch::CtrlNoAlt),
            // hangul-ok-end
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::SayClearLine,
    },
    Binding {
        id: B_SAY_SCROLL_UP,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::SayScrollUp,
    },
    Binding {
        id: B_SAY_SCROLL_DOWN,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::SayScrollDown,
    },
];

/// Bindings active in [`KeyContext::LiveMemo`] (`annot-plan` A-1, D-3).
///
/// Plain character keys are intentionally absent so all letters, digits, and Korean IME input
/// flow into the memo input buffer outside keymap bindings (same rule as [`KeyContext::LiveSay`]).
const LIVE_MEMO_BINDINGS: &[Binding] = &[
    Binding {
        id: B_MEMO_SUBMIT,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Save",
        clickable: true,
        action: Action::MemoSubmit,
    },
    Binding {
        id: B_MEMO_CANCEL,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Cancel",
        clickable: true,
        action: Action::MemoCancel,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoCursorLeft),
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: false,
        action: Action::MemoCursorLeft,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoCursorRight),
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: false,
        action: Action::MemoCursorRight,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoCursorHome),
        keys: &[KeyMatch::new(KeyCode::Home, ModMatch::NoCtrlAlt)],
        hint_key: "Home",
        hint_label: "",
        clickable: false,
        action: Action::MemoCursorHome,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoCursorEnd),
        keys: &[KeyMatch::new(KeyCode::End, ModMatch::NoCtrlAlt)],
        hint_key: "End",
        hint_label: "",
        clickable: false,
        action: Action::MemoCursorEnd,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoBackspace),
        keys: &[KeyMatch::new(KeyCode::Backspace, ModMatch::NoCtrlAlt)],
        hint_key: "Backspace",
        hint_label: "",
        clickable: false,
        action: Action::MemoBackspace,
    },
    Binding {
        id: BindingId::Live(LiveBinding::MemoDelete),
        keys: &[KeyMatch::new(KeyCode::Delete, ModMatch::NoCtrlAlt)],
        hint_key: "Del",
        hint_label: "",
        clickable: false,
        action: Action::MemoDelete,
    },
    Binding {
        id: B_MEMO_CLEAR_LINE,
        keys: &[
            KeyMatch::new(KeyCode::Char('u'), ModMatch::CtrlNoAlt),
            KeyMatch::new(KeyCode::Char('U'), ModMatch::CtrlNoAlt),
            // hangul-ok-begin: Korean IME key alias for Ctrl+U
            KeyMatch::new(KeyCode::Char('ㅕ'), ModMatch::CtrlNoAlt),
            // hangul-ok-end
        ],
        hint_key: "Ctrl+U",
        hint_label: " Clear",
        clickable: true,
        action: Action::MemoClearLine,
    },
    Binding {
        id: BindingId::Live(LiveBinding::SpeakerPrev),
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: false,
        action: Action::SpeakerSelect(false),
    },
    Binding {
        id: BindingId::Live(LiveBinding::SpeakerNext),
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: false,
        action: Action::SpeakerSelect(true),
    },
];

/// Bindings active in [`KeyContext::LangPanel`].
const LANG_PANEL_BINDINGS: &[Binding] = &[
    Binding {
        id: B_LANG_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Close,
    },
    Binding {
        id: B_LANG_PREV_ROW,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::LangPanelRow(LangPanelRow::Caption),
    },
    Binding {
        id: B_LANG_NEXT_ROW,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::LangPanelRow(LangPanelRow::Target),
    },
    Binding {
        id: B_LANG_PREV_VAL,
        keys: &[KeyMatch::new(KeyCode::Left, ModMatch::NoCtrlAlt)],
        hint_key: "←",
        hint_label: "",
        clickable: true,
        action: Action::LangPanelCycle(false),
    },
    Binding {
        id: B_LANG_NEXT_VAL,
        keys: &[KeyMatch::new(KeyCode::Right, ModMatch::NoCtrlAlt)],
        hint_key: "→",
        hint_label: "",
        clickable: true,
        action: Action::LangPanelCycle(true),
    },
    Binding {
        id: B_LANG_APPLY,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Apply",
        clickable: true,
        action: Action::ApplyLangPanel,
    },
];

/// Bindings active in [`KeyContext::LiveSave`] (`keep-plan` 3.4).
const LIVE_SAVE_BINDINGS: &[Binding] = &[
    Binding {
        id: B_SAVE_CLOSE,
        keys: &[KeyMatch::new(KeyCode::Esc, ModMatch::Any)],
        hint_key: "Esc",
        hint_label: " Close",
        clickable: true,
        action: Action::Close,
    },
    Binding {
        id: B_SAVE_PREV_ROW,
        keys: &[KeyMatch::new(KeyCode::Up, ModMatch::NoCtrlAlt)],
        hint_key: "↑",
        hint_label: "",
        clickable: true,
        action: Action::SavePanelMove(false),
    },
    Binding {
        id: B_SAVE_NEXT_ROW,
        keys: &[KeyMatch::new(KeyCode::Down, ModMatch::NoCtrlAlt)],
        hint_key: "↓",
        hint_label: "",
        clickable: true,
        action: Action::SavePanelMove(true),
    },
    Binding {
        id: B_SAVE_CONFIRM,
        keys: &[KeyMatch::new(KeyCode::Enter, ModMatch::NoCtrlAlt)],
        hint_key: "Enter",
        hint_label: " Save",
        clickable: true,
        action: Action::ConfirmSavePanel,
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
        HintItem::Sep,
        HintItem::Full(B_COACH),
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
        HintItem::Sep,
        HintItem::Full(B_COACH),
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

const LIVE_RECORD_ONLY_HINTS_WIDE: HintCandidates = &[
    &[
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
        HintItem::Sep,
        HintItem::Full(B_COACH),
    ],
    &[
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

const LIVE_RECORD_ONLY_HINTS_NARROW: HintCandidates = &[
    &[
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
        HintItem::Full(B_COACH),
    ],
    &[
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
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
        HintItem::Sep,
        HintItem::Full(B_F10_LANG),
    ],
    &[
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_F9_MIC),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
    ],
    &[
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_TAB_NEXT),
    ],
    &[
        HintItem::KeyOnly(B_F2_RECORD),
        HintItem::Sep,
        HintItem::KeyOnly(B_TAB_NEXT),
    ],
];

const LIVE_REPLY_OPEN_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_REPLY_COPY),
        HintItem::Sep,
        HintItem::Full(B_RETRY_REPLY),
        HintItem::Sep,
        HintItem::Full(B_CLOSE_REPLY),
        HintItem::Sep,
        HintItem::Full(B_COACH),
    ],
    &[
        HintItem::Full(B_REPLY_COPY),
        HintItem::Sep,
        HintItem::Full(B_RETRY_REPLY),
        HintItem::Sep,
        HintItem::Full(B_CLOSE_REPLY),
    ],
    &[
        HintItem::Full(B_REPLY_COPY),
        HintItem::Sep,
        HintItem::KeyOnly(B_RETRY_REPLY),
        HintItem::Sep,
        HintItem::KeyOnly(B_CLOSE_REPLY),
    ],
    &[
        HintItem::KeyOnly(B_REPLY_COPY),
        HintItem::Sep,
        HintItem::KeyOnly(B_CLOSE_REPLY),
    ],
];

const LIVE_REPLY_GENERATING_HINTS: HintCandidates = &[
    &[
        HintItem::Text("Suggesting…"),
        HintItem::Sep,
        HintItem::Full(B_Q_QUIT),
        HintItem::Sep,
        HintItem::Full(B_CANCEL_REPLY),
    ],
    &[
        HintItem::Text("Suggesting…"),
        HintItem::Sep,
        HintItem::Full(B_Q_QUIT),
    ],
    &[HintItem::Text("Suggesting…")],
];

const LANG_PANEL_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_LANG_PREV_ROW),
        HintItem::KeyOnly(B_LANG_NEXT_ROW),
        HintItem::Text(" Move"),
        HintItem::Sep,
        HintItem::KeyOnly(B_LANG_PREV_VAL),
        HintItem::KeyOnly(B_LANG_NEXT_VAL),
        HintItem::Text(" Change"),
        HintItem::Sep,
        HintItem::Full(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::Full(B_LANG_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_LANG_PREV_ROW),
        HintItem::KeyOnly(B_LANG_NEXT_ROW),
        HintItem::KeyOnly(B_LANG_PREV_VAL),
        HintItem::KeyOnly(B_LANG_NEXT_VAL),
        HintItem::Sep,
        HintItem::Full(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::Full(B_LANG_CLOSE),
    ],
    &[
        HintItem::Full(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::Full(B_LANG_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::KeyOnly(B_LANG_CLOSE),
    ],
];

const LIVE_IDLE_FRAMELESS_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::Full(B_Q_QUIT),
    ],
    &[
        HintItem::KeyOnly(B_ENTER_REPLY),
        HintItem::Sep,
        HintItem::KeyOnly(B_Q_QUIT),
    ],
];

const LIVE_RECORD_ONLY_FRAMELESS_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_F2_RECORD),
        HintItem::Sep,
        HintItem::Full(B_Q_QUIT),
    ],
    &[HintItem::Full(B_Q_QUIT)],
];

const LIVE_SAY_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_SAY_SUBMIT),
        HintItem::Sep,
        HintItem::KeyOnly(B_SAY_SCROLL_UP),
        HintItem::KeyOnly(B_SAY_SCROLL_DOWN),
        HintItem::Text(" Scroll"),
        HintItem::Sep,
        HintItem::Full(B_SAY_CLEAR_LINE),
        HintItem::Sep,
        HintItem::Full(B_SAY_EXIT),
    ],
    &[
        HintItem::Full(B_SAY_SUBMIT),
        HintItem::Sep,
        HintItem::Full(B_SAY_CLEAR_LINE),
        HintItem::Sep,
        HintItem::Full(B_SAY_EXIT),
    ],
    &[
        HintItem::Full(B_SAY_SUBMIT),
        HintItem::Sep,
        HintItem::Full(B_SAY_EXIT),
    ],
    &[
        HintItem::KeyOnly(B_SAY_SUBMIT),
        HintItem::Sep,
        HintItem::KeyOnly(B_SAY_EXIT),
    ],
];

const LIVE_MEMO_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_MEMO_SUBMIT),
        HintItem::Sep,
        HintItem::Full(B_MEMO_CLEAR_LINE),
        HintItem::Sep,
        HintItem::Full(B_MEMO_CANCEL),
    ],
    &[
        HintItem::Full(B_MEMO_SUBMIT),
        HintItem::Sep,
        HintItem::Full(B_MEMO_CANCEL),
    ],
    &[
        HintItem::KeyOnly(B_MEMO_SUBMIT),
        HintItem::Sep,
        HintItem::KeyOnly(B_MEMO_CANCEL),
    ],
];

const LANG_PANEL_FRAMELESS_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::Full(B_LANG_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_LANG_APPLY),
        HintItem::Sep,
        HintItem::KeyOnly(B_LANG_CLOSE),
    ],
];

const LIVE_SAVE_HINTS: HintCandidates = &[
    &[
        HintItem::KeyOnly(B_SAVE_PREV_ROW),
        HintItem::KeyOnly(B_SAVE_NEXT_ROW),
        HintItem::Text(" Move"),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_SAVE_PREV_ROW),
        HintItem::KeyOnly(B_SAVE_NEXT_ROW),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CLOSE),
    ],
    &[
        HintItem::Full(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::KeyOnly(B_SAVE_CLOSE),
    ],
];

const LIVE_SAVE_FRAMELESS_HINTS: HintCandidates = &[
    &[
        HintItem::Full(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::Full(B_SAVE_CLOSE),
    ],
    &[
        HintItem::KeyOnly(B_SAVE_CONFIRM),
        HintItem::Sep,
        HintItem::KeyOnly(B_SAVE_CLOSE),
    ],
];

/// Returns Live-screen bindings for `ctx`.
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::LiveIdle | KeyContext::LiveRecordOnly => LIVE_IDLE_BINDINGS,
        KeyContext::LiveReplyOpen => LIVE_REPLY_OPEN_BINDINGS,
        KeyContext::LiveReplyGenerating => LIVE_REPLY_GENERATING_BINDINGS,
        KeyContext::LiveSay => LIVE_SAY_BINDINGS,
        KeyContext::LiveMemo => LIVE_MEMO_BINDINGS,
        KeyContext::LangPanel => LANG_PANEL_BINDINGS,
        KeyContext::LiveSave => LIVE_SAVE_BINDINGS,
        _ => &[],
    }
}

/// Returns Live-screen hint candidates for `ctx` at frame interior width `inner_w`.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::LiveIdle if inner_w >= 100 => LIVE_IDLE_HINTS_WIDE,
        KeyContext::LiveIdle => LIVE_IDLE_HINTS_NARROW,
        KeyContext::LiveRecordOnly if inner_w >= 100 => LIVE_RECORD_ONLY_HINTS_WIDE,
        KeyContext::LiveRecordOnly => LIVE_RECORD_ONLY_HINTS_NARROW,
        KeyContext::LiveReplyOpen => LIVE_REPLY_OPEN_HINTS,
        KeyContext::LiveReplyGenerating => LIVE_REPLY_GENERATING_HINTS,
        KeyContext::LiveSay => LIVE_SAY_HINTS,
        KeyContext::LiveMemo => LIVE_MEMO_HINTS,
        KeyContext::LangPanel => LANG_PANEL_HINTS,
        KeyContext::LiveSave => LIVE_SAVE_HINTS,
        _ => &[],
    }
}

/// Returns frameless narrow-window footer hint candidates for `ctx`.
#[must_use]
pub(crate) fn frameless_hint_candidates(ctx: KeyContext) -> HintCandidates {
    match ctx {
        KeyContext::LiveCoachPanel => crate::keymap::hint_candidates(ctx, 0),
        KeyContext::LiveSave => LIVE_SAVE_FRAMELESS_HINTS,
        KeyContext::LiveMemo => LIVE_MEMO_HINTS,
        KeyContext::LangPanel => LANG_PANEL_FRAMELESS_HINTS,
        KeyContext::LiveReplyGenerating => LIVE_REPLY_GENERATING_HINTS,
        KeyContext::LiveReplyOpen => LIVE_REPLY_OPEN_HINTS,
        KeyContext::LiveRecordOnly => LIVE_RECORD_ONLY_FRAMELESS_HINTS,
        _ => LIVE_IDLE_FRAMELESS_HINTS,
    }
}

/// Performs a Live-screen or F10 language panel [`Action`] on `state` (`screens-plan` 4.2 A-1).
pub(crate) fn perform(state: &mut TuiState, action: Action, now: Instant) -> (bool, TuiAction) {
    match action {
        Action::ClearLive => {
            let keep_from = state.clear_live();
            (true, TuiAction::Command(UiCommand::ClearLive { keep_from }))
        }
        Action::OpenLangPanel => {
            state.open_lang_panel();
            (true, TuiAction::None)
        }
        Action::OpenSavePanel => (state.open_save_panel(), TuiAction::None),
        Action::RangeSummary => state.trigger_range_summary(),
        Action::OpenCoach => state.open_coach(now),
        Action::CancelReply => (false, TuiAction::Command(UiCommand::CancelReply)),
        Action::Reply => {
            if let Some(cmd) = state.trigger_reply_request() {
                (false, TuiAction::Command(cmd))
            } else {
                (false, TuiAction::None)
            }
        }
        Action::Copy(idx) => {
            if state.is_reply_open() {
                if let Some((en, _)) = state.live.reply_options.get(idx) {
                    state.live.copied_index = Some(idx);
                    state.live.copied_until = Some(now + COPY_FEEDBACK_DURATION);
                    return (true, TuiAction::CopyToClipboard(en.clone()));
                }
            }
            (false, TuiAction::None)
        }
        Action::Close => {
            if state.live.save_panel.take().is_some() || state.live.lang_panel.take().is_some() {
                (true, TuiAction::None)
            } else if state.is_reply_open() {
                state.live.reply_open = false;
                state.live.copied_index = None;
                state.live.copied_until = None;
                (true, TuiAction::None)
            } else {
                (false, TuiAction::None)
            }
        }
        Action::ToggleNotesPane => (state.toggle_notes_pane(), TuiAction::None),
        Action::Memo => (state.open_memo_input(), TuiAction::None),
        Action::Pin => state.trigger_pin_keynote(),
        Action::Focus(focus) => (perform_live_focus(state, focus), TuiAction::None),
        Action::ScrollUp(step) => perform_live_scroll_up(state, step),
        Action::ScrollDown(step) => (perform_live_scroll_down(state, step), TuiAction::None),
        Action::Home => match state.live_focus() {
            // L-7 / notesplit 3.4: Home scrolls to top when Notes or Summary is focused.
            LiveFocus::Notes => (state.notes_scroll_home(), TuiAction::None),
            LiveFocus::Summary => (state.summary_scroll_home(), TuiAction::None),
            _ => (false, TuiAction::None),
        },
        Action::End => (perform_live_scroll_end(state), TuiAction::None),
        Action::LangPanelRow(row) => {
            if let Some(ref mut panel) = state.live.lang_panel {
                let changed = panel.selected_row != row;
                panel.selected_row = row;
                return (changed, TuiAction::None);
            }
            (false, TuiAction::None)
        }
        Action::LangPanelCycle(forward) => (state.cycle_lang_panel_value(forward), TuiAction::None),
        Action::ApplyLangPanel => state.apply_lang_panel(),
        Action::SavePanelMove(forward) => {
            if let Some(ref mut panel) = state.live.save_panel {
                (panel.move_selection(forward), TuiAction::None)
            } else {
                (false, TuiAction::None)
            }
        }
        Action::ConfirmSavePanel => state.confirm_save_panel(),
        Action::SaySubmit => {
            if let Some((id, text)) = state.live.say.submit() {
                (true, TuiAction::Command(UiCommand::Compose { id, text }))
            } else {
                (false, TuiAction::None)
            }
        }
        Action::SayCursorLeft => (state.live.say.move_left(), TuiAction::None),
        Action::SayCursorRight => (state.live.say.move_right(), TuiAction::None),
        Action::SayCursorHome => (state.live.say.move_home(), TuiAction::None),
        Action::SayCursorEnd => (state.live.say.move_end(), TuiAction::None),
        Action::SayBackspace => (state.live.say.backspace(), TuiAction::None),
        Action::SayDelete => (state.live.say.delete(), TuiAction::None),
        Action::SayClearLine => (state.live.say.clear_line(), TuiAction::None),
        Action::SayScrollUp => (state.live.say.scroll_up(1), TuiAction::None),
        Action::SayScrollDown => (state.live.say.scroll_down(1), TuiAction::None),
        Action::MemoSubmit if state.live.speaker_popup.is_some() => state.submit_speaker_popup(),
        Action::MemoSubmit => state.submit_memo_input(),
        Action::OpenSpeakerPopup => (state.open_speaker_popup(), TuiAction::None),
        Action::SpeakerSelect(forward) => (state.move_speaker_selection(forward), TuiAction::None),
        Action::MemoCancel => (state.cancel_memo_input(), TuiAction::None),
        Action::MemoCursorLeft => (
            state.live.active_input_mut().is_some_and(|m| m.move_left()),
            TuiAction::None,
        ),
        Action::MemoCursorRight => (
            state
                .live
                .active_input_mut()
                .is_some_and(|m| m.move_right()),
            TuiAction::None,
        ),
        Action::MemoCursorHome => (
            state.live.active_input_mut().is_some_and(|m| m.move_home()),
            TuiAction::None,
        ),
        Action::MemoCursorEnd => (
            state.live.active_input_mut().is_some_and(|m| m.move_end()),
            TuiAction::None,
        ),
        Action::MemoBackspace => (
            state.live.active_input_mut().is_some_and(|m| m.backspace()),
            TuiAction::None,
        ),
        Action::MemoDelete => (
            state.live.active_input_mut().is_some_and(|m| m.delete()),
            TuiAction::None,
        ),
        Action::MemoClearLine => (
            state
                .live
                .active_input_mut()
                .is_some_and(|m| m.clear_line()),
            TuiAction::None,
        ),
        _ => (false, TuiAction::None),
    }
}

fn perform_live_focus(state: &mut TuiState, focus: LiveFocus) -> bool {
    match focus {
        LiveFocus::Notes => match state.live_focus() {
            LiveFocus::Notes if state.is_summary_pane_visible() => {
                state.set_live_focus(LiveFocus::Summary)
            }
            LiveFocus::Summary => false,
            _ => state.set_live_focus(LiveFocus::Notes),
        },
        LiveFocus::Translation => match state.live_focus() {
            LiveFocus::Summary => state.set_live_focus(LiveFocus::Notes),
            _ => state.set_live_focus(LiveFocus::Translation),
        },
        other => state.set_live_focus(other),
    }
}

fn perform_live_scroll_up(state: &mut TuiState, step: ScrollStep) -> (bool, TuiAction) {
    match (state.live_focus(), step) {
        (LiveFocus::Notes, ScrollStep::Line) if state.selected_note_item().is_some() => {
            (state.move_selected_note_item(false), TuiAction::None)
        }
        (LiveFocus::Notes, ScrollStep::Line) => (state.notes_scroll_up(1), TuiAction::None),
        (LiveFocus::Notes, ScrollStep::Page) => {
            let page = state.live.notes_viewport_height.saturating_sub(1).max(1);
            (state.notes_scroll_up(page), TuiAction::None)
        }
        (LiveFocus::Summary, ScrollStep::Line) => (state.summary_scroll_up(1), TuiAction::None),
        (LiveFocus::Summary, ScrollStep::Page) => {
            let page = state.live.summary_viewport_height.saturating_sub(1).max(1);
            (state.summary_scroll_up(page), TuiAction::None)
        }
        (_, ScrollStep::Line) => state.scroll_up_live(1),
        (_, ScrollStep::Page) => {
            let page = state.live.last_viewport_height.saturating_sub(1).max(1);
            state.scroll_up_live(page)
        }
    }
}

fn perform_live_scroll_down(state: &mut TuiState, step: ScrollStep) -> bool {
    match (state.live_focus(), step) {
        (LiveFocus::Notes, ScrollStep::Line) if state.selected_note_item().is_some() => {
            state.move_selected_note_item(true)
        }
        (LiveFocus::Notes, ScrollStep::Line) => state.notes_scroll_down(1),
        (LiveFocus::Notes, ScrollStep::Page) => {
            let page = state.live.notes_viewport_height.saturating_sub(1).max(1);
            state.notes_scroll_down(page)
        }
        (LiveFocus::Summary, ScrollStep::Line) => state.summary_scroll_down(1),
        (LiveFocus::Summary, ScrollStep::Page) => {
            let page = state.live.summary_viewport_height.saturating_sub(1).max(1);
            state.summary_scroll_down(page)
        }
        (_, ScrollStep::Line) => state.scroll_down(1),
        (_, ScrollStep::Page) => {
            let page = state.live.last_viewport_height.saturating_sub(1).max(1);
            state.scroll_down(page)
        }
    }
}

fn perform_live_scroll_end(state: &mut TuiState) -> bool {
    match state.live_focus() {
        LiveFocus::Notes => state.notes_scroll_end(),
        LiveFocus::Summary => state.summary_scroll_end(),
        _ => {
            let max_scroll = state
                .live
                .last_total_lines
                .saturating_sub(state.live.last_viewport_height);
            let changed = !state.live.follow || state.live.scroll_top != max_scroll;
            state.live.follow = true;
            state.live.scroll_top = max_scroll;
            state.live.pending_scroll_anchor = None;
            changed
        }
    }
}

pub(crate) fn resolve_lang_panel_caption(
    status: &rtt_session_core::LanguageStatus,
) -> (
    Option<rtt_core::CaptionLocale>,
    Option<rtt_core::CaptionLocale>,
) {
    let current_caption = match &status.caption {
        CaptionLocaleState::Set(loc) => Some(*loc),
        CaptionLocaleState::Applying { to }
        | CaptionLocaleState::NeedsRestart { to }
        | CaptionLocaleState::Failed { to, .. } => Some(*to),
        CaptionLocaleState::Unknown => None,
    };
    let selected_caption = match current_caption {
        Some(loc) if status.installed.contains(&loc) => Some(loc),
        Some(loc) if status.installed.is_empty() => Some(loc),
        _ => status.installed.first().copied(),
    };
    let original_caption = match &status.caption {
        CaptionLocaleState::Set(loc) => Some(*loc),
        CaptionLocaleState::Applying { to } => Some(*to),
        CaptionLocaleState::Unknown
        | CaptionLocaleState::NeedsRestart { .. }
        | CaptionLocaleState::Failed { .. } => None,
    };
    (selected_caption, original_caption)
}

impl TuiState {
    pub(crate) fn open_lang_panel(&mut self) {
        // Opening the language panel closes the reply dock and save panel if open (U-L1, T-1).
        self.live.reply_open = false;
        self.live.copied_index = None;
        self.live.copied_until = None;
        self.live.save_panel = None;
        self.live.memo_input = None;
        self.live.pending_note_delete = None;

        let (selected_caption, original_caption) =
            resolve_lang_panel_caption(&self.language_status);

        self.live.lang_panel = Some(LangPanelState {
            selected_row: LangPanelRow::Caption,
            selected_caption,
            original_caption,
            selected_target: self.language_status.target,
            original_target: self.language_status.target,
        });
    }

    /// Synchronizes an open F10 language panel with an incoming `SessionUpdate::Languages`
    /// (`langsync` LS-2): updates `original_*` to the new values and advances any untouched
    /// `selected_*` while preserving user-chosen values.
    pub(crate) fn sync_lang_panel_with_languages(
        &mut self,
        prev_selected_caption: Option<rtt_core::CaptionLocale>,
    ) -> bool {
        let Some(ref mut panel) = self.live.lang_panel else {
            return false;
        };
        let (new_selected_caption, new_original_caption) =
            resolve_lang_panel_caption(&self.language_status);
        let new_target = self.language_status.target;
        let prev_orig_target = panel.original_target;
        let mut changed = false;

        if panel.original_caption != new_original_caption {
            panel.original_caption = new_original_caption;
            changed = true;
        }
        if panel.selected_caption == prev_selected_caption
            && panel.selected_caption != new_selected_caption
        {
            panel.selected_caption = new_selected_caption;
            changed = true;
        }
        if panel.original_target != new_target {
            panel.original_target = new_target;
            changed = true;
        }
        if panel.selected_target == prev_orig_target && panel.selected_target != new_target {
            panel.selected_target = new_target;
            changed = true;
        }
        changed
    }

    fn cycle_lang_panel_value(&mut self, forward: bool) -> bool {
        let Some(ref mut panel) = self.live.lang_panel else {
            return false;
        };
        match panel.selected_row {
            LangPanelRow::Caption => {
                let installed = &self.language_status.installed;
                if self.settings.running_engine.is_streaming() || installed.len() <= 1 {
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

    fn apply_lang_panel(&mut self) -> (bool, TuiAction) {
        let Some(panel) = self.live.lang_panel.take() else {
            return (false, TuiAction::None);
        };
        let mut cmds = Vec::new();
        if let Some(loc) = panel.selected_caption {
            if !self.settings.running_engine.is_streaming() && panel.original_caption != Some(loc) {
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
}
