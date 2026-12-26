//! Single-source keymap contract, global key table, and dispatch/hint helpers (`screens-plan` 4.1).

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::hit::HitTarget;
use crate::onboarding::{OnboardingBinding, OnboardingKeyAction};
use crate::screens::live::keys::LiveBinding;
use crate::screens::player::keys::PlayerBinding;
use crate::screens::range_summary::RangeSummaryBinding;
use crate::screens::sessions::keys::SessionsBinding;
use crate::screens::settings::keys::SettingsBinding;
use crate::state::{LangPanelRow, LiveFocus};

/// Modifier matching rule for a [`KeyMatch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModMatch {
    /// Neither Control nor Alt is held (Shift allowed).
    NoCtrlAlt,
    /// Neither Control, Alt, nor Shift is held.
    NoCtrlAltNoShift,
    /// Shift is held without Control or Alt.
    ShiftNoCtrlAlt,
    /// Control is held without Alt (Shift allowed).
    CtrlNoAlt,
    /// Any modifier combination matches.
    Any,
}

impl ModMatch {
    /// Returns `true` when `mods` satisfies this modifier rule.
    #[must_use]
    pub(crate) const fn matches(self, mods: KeyModifiers) -> bool {
        match self {
            Self::NoCtrlAlt => !mods.intersects(KeyModifiers::CONTROL.union(KeyModifiers::ALT)),
            Self::NoCtrlAltNoShift => !mods.intersects(
                KeyModifiers::CONTROL
                    .union(KeyModifiers::ALT)
                    .union(KeyModifiers::SHIFT),
            ),
            Self::ShiftNoCtrlAlt => {
                mods.contains(KeyModifiers::SHIFT)
                    && !mods.intersects(KeyModifiers::CONTROL.union(KeyModifiers::ALT))
            }
            Self::CtrlNoAlt => {
                mods.contains(KeyModifiers::CONTROL) && !mods.contains(KeyModifiers::ALT)
            }
            Self::Any => true,
        }
    }
}

/// One physical/IME key trigger in a [`Binding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyMatch {
    pub(crate) code: KeyCode,
    pub(crate) mods: ModMatch,
}

impl KeyMatch {
    /// Creates a new [`KeyMatch`] for `code` and `mods`.
    #[must_use]
    pub(crate) const fn new(code: KeyCode, mods: ModMatch) -> Self {
        Self { code, mods }
    }

    /// Returns `true` when `key` matches this trigger.
    #[must_use]
    pub(crate) fn matches(self, key: &KeyEvent) -> bool {
        self.code == key.code && self.mods.matches(key.modifiers)
    }

    /// Converts this key trigger into the synthetic [`HitTarget`] used for clickable hint items.
    #[must_use]
    pub(crate) const fn to_hit_target(self) -> HitTarget {
        match self.mods {
            ModMatch::CtrlNoAlt => HitTarget::KeyWith(self.code, KeyModifiers::CONTROL),
            ModMatch::ShiftNoCtrlAlt => HitTarget::KeyWith(self.code, KeyModifiers::SHIFT),
            ModMatch::NoCtrlAlt | ModMatch::NoCtrlAltNoShift | ModMatch::Any => {
                HitTarget::Key(self.code)
            }
        }
    }
}

/// Unique identifier for a binding in the crate, partitioned by screen so parallel M1 workers
/// never conflict when adding screen-local bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindingId {
    Global(GlobalBinding),
    Live(LiveBinding),
    RangeSummary(RangeSummaryBinding),
    Sessions(SessionsBinding),
    Player(PlayerBinding),
    Settings(SettingsBinding),
    Onboarding(OnboardingBinding),
}

/// Global binding identifiers (`KeyContext::Global`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalBinding {
    NextTab,
    PrevTab,
    Settings,
    Record,
    CycleMode,
    NewSession,
    Summary,
    CycleMic,
    Quit,
}

/// Scroll granularity shared by scroll actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollStep {
    Line,
    Page,
}

/// Screen-level semantic action performed when a [`Binding`] triggers (`screens-plan` 4.2 A-1).
///
/// In M1, W2 and W3 may append screen-specific variants marked `// W2` or `// W3` (section 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    // Global actions
    NextTab,
    PrevTab,
    ToggleSettings,
    ToggleRecording,
    CycleMode,
    NewSession,
    RequestSummary,
    CycleMic,
    Quit,

    // Live actions
    ClearLive,
    OpenLangPanel,
    OpenCoach,
    CancelReply,
    OpenSavePanel,
    RangeSummary,
    RangeSummarySave,
    RangeSummaryCopy,
    RangeSummaryClose,
    Reply,
    Copy(usize),
    Close,
    ToggleNotesPane,
    Memo,
    Pin,
    Focus(LiveFocus),
    ScrollUp(ScrollStep),
    ScrollDown(ScrollStep),
    Home,
    End,
    LangPanelRow(LangPanelRow),
    LangPanelCycle(bool),
    ApplyLangPanel,
    SavePanelMove(bool),
    ConfirmSavePanel,
    SaySubmit,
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
    OpenSpeakerPopup,
    SpeakerSelect(bool),

    // Sessions / Rename / Explorer / Player actions
    OpenExplorer,       // W2
    CancelPendingTrash, // W2
    OpenSession,        // W2
    ContinueSession,    // W2
    StartRename,        // W2
    TrashSession,       // W2
    RenameConfirm,      // W2
    RenameCancel,       // W2
    RenameBackspace,    // W2
    ExplorerOpen,       // W2
    ExplorerParent,     // W2
    ExplorerDrives,     // W2
    ExplorerClose,      // W2
    PlayPause,          // W2
    SeekBy(i64),        // W2
    PlayerJump,         // W2
    ClosePlayer,        // W2

    // Settings actions
    Settings(crate::screens::settings::keys::SettingsAction), // W3

    // First-run onboarding actions
    Onboarding(OnboardingKeyAction),
}

/// One key binding: triggers, hint text, clickability, and semantic action (`screens-plan` 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) id: BindingId,
    /// First entry is the click target; Korean IME aliases and alternates follow.
    pub(crate) keys: &'static [KeyMatch],
    pub(crate) hint_key: &'static str,
    /// Leading space as rendered today (e.g. `" Summary"`), or `""` when unlabeled.
    pub(crate) hint_label: &'static str,
    /// `false` for non-clickable range hints such as `"1-3"`.
    pub(crate) clickable: bool,
    pub(crate) action: Action,
}

impl Binding {
    /// Returns the click [`HitTarget`] for this binding when clickable and backed by a key.
    #[must_use]
    pub(crate) fn click_target(&self) -> Option<HitTarget> {
        if self.clickable {
            self.keys.first().map(|km| km.to_hit_target())
        } else {
            None
        }
    }
}

/// One hint-bar item referencing a [`Binding`] instead of duplicating key/label text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HintItem {
    /// Renders `hint_key` (highlighted) + `hint_label` (muted), both clickable if `binding.clickable`.
    Full(BindingId),
    /// Renders `hint_key` (highlighted) + custom `label` (muted), both clickable if `binding.clickable`.
    WithLabel(BindingId, &'static str),
    /// Renders only `hint_key` (highlighted), clickable if `binding.clickable`.
    KeyOnly(BindingId),
    /// Renders `" · "` (muted, non-clickable).
    Sep,
    /// Fixed muted text (non-clickable), e.g. `"Suggesting…"` or `" Seek"`.
    Text(&'static str),
}

/// Hint candidates for one context: widest first, the first that fits is drawn.
pub(crate) type HintCandidates = &'static [&'static [HintItem]];

/// Active key/hint context (resolution order matches `screens-plan` section 2 & 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyContext {
    Global,
    LiveIdle,
    LiveRecordOnly,
    LiveReplyOpen,
    LiveReplyGenerating,
    LiveCoachPanel,
    LiveSay,
    LiveMemo,
    LangPanel,
    LiveSave,
    /// Centered ad-hoc range summary popup (`Loading` / `Writing` / `Done`, `timeline-plan` S-3).
    RangeSummary,
    /// Centered ad-hoc range summary popup in `Failed` state (`Shift+F8 Retry`, `timeline-plan` S-3).
    RangeSummaryFailed,
    Sessions,
    SessionsRename,
    Explorer,
    Player,
    SettingsOverview,
    SettingsKeyInput,
    SettingsModelPicker,
    SettingsDestinationPicker,
    SettingsReviewMenu,
    SettingsReviewDbPicker,
    /// Shared dropdown selector inside the Settings popup (`setpop-plan` 3.3).
    SettingsDropdown,
    /// First-run onboarding: Windows Live Captions unavailable.
    OnboardingCaptionsMissing,
    /// First-run onboarding: waiting for Live Captions consent / download.
    OnboardingCaptionsConsent,
    /// First-run onboarding: Live Captions consent window closed or failed to launch.
    OnboardingCaptionsClosed,
    /// First-run onboarding: API key entry.
    OnboardingKey,
    /// First-run onboarding: model picker.
    OnboardingModel,
}

impl KeyContext {
    /// Returns `true` when global shortcuts (`Global`) are active alongside this context.
    #[must_use]
    pub(crate) const fn inherits_global(self) -> bool {
        matches!(
            self,
            Self::LiveIdle
                | Self::LiveRecordOnly
                | Self::LiveReplyOpen
                | Self::LiveReplyGenerating
                | Self::LiveSay
                | Self::LiveMemo
                | Self::Sessions
                | Self::Player
        )
    }
}

/// Global bindings active on Live, Sessions, and Player (and Tab/Shift+Tab on SettingsOverview).
pub(crate) const GLOBAL_BINDINGS: &[Binding] = &[
    Binding {
        id: BindingId::Global(GlobalBinding::PrevTab),
        keys: &[
            KeyMatch::new(KeyCode::BackTab, ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Tab, ModMatch::ShiftNoCtrlAlt),
        ],
        hint_key: "Shift+Tab",
        hint_label: " Prev tab",
        clickable: true,
        action: Action::PrevTab,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::NextTab),
        keys: &[KeyMatch::new(KeyCode::Tab, ModMatch::NoCtrlAltNoShift)],
        hint_key: "Tab",
        hint_label: " Next tab",
        clickable: true,
        action: Action::NextTab,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::Settings),
        keys: &[KeyMatch::new(KeyCode::F(1), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F1",
        hint_label: " Settings",
        clickable: true,
        action: Action::ToggleSettings,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::Record),
        keys: &[KeyMatch::new(KeyCode::F(2), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F2",
        hint_label: " Record",
        clickable: true,
        action: Action::ToggleRecording,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::CycleMode),
        keys: &[KeyMatch::new(KeyCode::F(3), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F3",
        hint_label: " Mode",
        clickable: true,
        action: Action::CycleMode,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::NewSession),
        keys: &[KeyMatch::new(KeyCode::F(4), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F4",
        hint_label: " New",
        clickable: true,
        action: Action::NewSession,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::Summary),
        keys: &[KeyMatch::new(KeyCode::F(8), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F8",
        hint_label: " Summary",
        clickable: true,
        action: Action::RequestSummary,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::CycleMic),
        keys: &[KeyMatch::new(KeyCode::F(9), ModMatch::NoCtrlAltNoShift)],
        hint_key: "F9",
        hint_label: " Mic",
        clickable: true,
        action: Action::CycleMic,
    },
    Binding {
        id: BindingId::Global(GlobalBinding::Quit),
        keys: &[
            KeyMatch::new(KeyCode::Char('q'), ModMatch::NoCtrlAlt),
            KeyMatch::new(KeyCode::Char('Q'), ModMatch::NoCtrlAlt),
            // hangul-ok-begin: Korean IME key alias for q (B-3)
            KeyMatch::new(KeyCode::Char('ㅂ'), ModMatch::NoCtrlAlt),
            // hangul-ok-end
        ],
        hint_key: "q",
        hint_label: " Quit",
        clickable: true,
        action: Action::Quit,
    },
];

/// Returns the binding table owned by `ctx` (`screens-plan` 4.1 K-2).
#[must_use]
pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding] {
    match ctx {
        KeyContext::Global => GLOBAL_BINDINGS,
        KeyContext::LiveIdle
        | KeyContext::LiveRecordOnly
        | KeyContext::LiveReplyOpen
        | KeyContext::LiveReplyGenerating
        | KeyContext::LiveSay
        | KeyContext::LiveMemo
        | KeyContext::LangPanel
        | KeyContext::LiveSave => crate::screens::live::keys::bindings(ctx),
        KeyContext::RangeSummary | KeyContext::RangeSummaryFailed => {
            crate::screens::range_summary::bindings(ctx)
        }
        KeyContext::Sessions | KeyContext::SessionsRename | KeyContext::Explorer => {
            crate::screens::sessions::keys::bindings(ctx)
        }
        KeyContext::Player => crate::screens::player::keys::bindings(ctx),
        KeyContext::SettingsOverview
        | KeyContext::SettingsKeyInput
        | KeyContext::SettingsModelPicker
        | KeyContext::SettingsDestinationPicker
        | KeyContext::SettingsReviewMenu
        | KeyContext::SettingsReviewDbPicker
        | KeyContext::LiveCoachPanel
        | KeyContext::SettingsDropdown => crate::screens::settings::keys::bindings(ctx),
        KeyContext::OnboardingCaptionsMissing
        | KeyContext::OnboardingCaptionsConsent
        | KeyContext::OnboardingCaptionsClosed
        | KeyContext::OnboardingKey
        | KeyContext::OnboardingModel => crate::onboarding::bindings(ctx),
    }
}

/// Returns the ordered hint candidates for `ctx` at frame interior width `inner_w`.
#[must_use]
pub(crate) fn hint_candidates(ctx: KeyContext, inner_w: usize) -> HintCandidates {
    match ctx {
        KeyContext::Global => &[],
        KeyContext::LiveIdle
        | KeyContext::LiveRecordOnly
        | KeyContext::LiveReplyOpen
        | KeyContext::LiveReplyGenerating
        | KeyContext::LiveSay
        | KeyContext::LiveMemo
        | KeyContext::LangPanel
        | KeyContext::LiveSave => crate::screens::live::keys::hint_candidates(ctx, inner_w),
        KeyContext::RangeSummary | KeyContext::RangeSummaryFailed => {
            crate::screens::range_summary::hint_candidates(ctx, inner_w)
        }
        KeyContext::Sessions | KeyContext::SessionsRename | KeyContext::Explorer => {
            crate::screens::sessions::keys::hint_candidates(ctx, inner_w)
        }
        KeyContext::Player => crate::screens::player::keys::hint_candidates(ctx, inner_w),
        KeyContext::SettingsOverview
        | KeyContext::SettingsKeyInput
        | KeyContext::SettingsModelPicker
        | KeyContext::SettingsDestinationPicker
        | KeyContext::SettingsReviewMenu
        | KeyContext::SettingsReviewDbPicker
        | KeyContext::LiveCoachPanel
        | KeyContext::SettingsDropdown => {
            crate::screens::settings::keys::hint_candidates(ctx, inner_w)
        }
        KeyContext::OnboardingCaptionsMissing
        | KeyContext::OnboardingCaptionsConsent
        | KeyContext::OnboardingCaptionsClosed
        | KeyContext::OnboardingKey
        | KeyContext::OnboardingModel => crate::onboarding::hint_candidates(ctx, inner_w),
    }
}

/// Returns the ordered frameless narrow-window footer hint candidates for `ctx`.
#[must_use]
pub(crate) fn frameless_hint_candidates(ctx: KeyContext) -> HintCandidates {
    crate::screens::live::keys::frameless_hint_candidates(ctx)
}

/// Looks up the first [`Binding`] in `ctx` whose `keys` match `key`.
#[must_use]
pub(crate) fn lookup(ctx: KeyContext, key: &KeyEvent) -> Option<&'static Binding> {
    bindings(ctx)
        .iter()
        .find(|b| b.keys.iter().any(|km| km.matches(key)))
}

/// Resolves a [`BindingId`] referenced by a [`HintItem`] in `ctx`, consulting `Global`
/// when `ctx` inherits global shortcuts.
#[must_use]
pub(crate) fn find_binding(ctx: KeyContext, id: BindingId) -> Option<&'static Binding> {
    if let Some(b) = bindings(ctx).iter().find(|b| b.id == id) {
        return Some(b);
    }
    if ctx.inherits_global() {
        return GLOBAL_BINDINGS.iter().find(|b| b.id == id);
    }
    None
}
