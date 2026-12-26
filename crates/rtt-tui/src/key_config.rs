//! User-configurable runtime keymap, key-spec parsing, Korean 2-beolsik aliases,
//! conflict checking, and `rtt --keys` formatting (`split-plan` section 5).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_runtime::app::load_tui_config;

use crate::hit::HitTarget;
use crate::keymap::{
    self, Binding, BindingId, GlobalBinding, KeyContext, KeyMatch, ModMatch, GLOBAL_BINDINGS,
};
use crate::screens::live::keys::LiveBinding;
use crate::screens::range_summary::RangeSummaryBinding;

/// Actions whose shortcuts can be customized via `"keys"` in `tui.json` (`split-plan` 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RebindableAction {
    /// Start or stop recording (`F2`).
    Record,
    /// Cycle operating mode (`F3`).
    Mode,
    /// Start a new session (`F4`).
    NewSession,
    /// Request a note summary (`F8`).
    Summary,
    /// Cycle microphone mode (`F9`).
    Mic,
    /// Open the language panel (`F10`).
    Language,
    /// Clear the Live screen (`Ctrl+L`).
    Clear,
    /// Toggle the Live notes pane (`n`).
    Notes,
    /// Request or retry reply suggestions (`Enter`).
    Reply,
    /// Focus the Live Say pane (`i`).
    Say,
    /// Open the Live save panel (`Ctrl+S`).
    Save,
    /// Open or close the Settings popup (`F1`).
    Settings,
    /// Summarize a selected time range or reopen the range summary popup (`Shift+F8`).
    RangeSummary,
    /// Open the Live memo input line (`m`).
    Memo,
    /// Pin the selected Live caption lines as a key point (`k`).
    Pin,
}

impl RebindableAction {
    /// Total number of configurable actions.
    pub const COUNT: usize = 15;

    /// All configurable actions in display order (`split-plan` 5.1, `say-plan` 3.4,
    /// `keep-plan` 3.4, `setpop-plan` 3.1, `timeline-plan` 4 S-1, `annot-plan` C0-3).
    pub const ALL: [Self; Self::COUNT] = [
        Self::Record,
        Self::Mode,
        Self::NewSession,
        Self::Summary,
        Self::Mic,
        Self::Language,
        Self::Clear,
        Self::Notes,
        Self::Reply,
        Self::Say,
        Self::Save,
        Self::Settings,
        Self::RangeSummary,
        Self::Memo,
        Self::Pin,
    ];

    /// Canonical action name used in `tui.json`'s `"keys"` object.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Mode => "mode",
            Self::NewSession => "new_session",
            Self::Summary => "summary",
            Self::Mic => "mic",
            Self::Language => "language",
            Self::Clear => "clear",
            Self::Notes => "notes",
            Self::Reply => "reply",
            Self::Say => "say",
            Self::Save => "save",
            Self::Settings => "settings",
            Self::RangeSummary => "range_summary",
            Self::Memo => "memo",
            Self::Pin => "pin",
        }
    }

    /// Default key label rendered in hints and `rtt --keys`.
    #[must_use]
    pub const fn default_key(self) -> &'static str {
        match self {
            Self::Record => "F2",
            Self::Mode => "F3",
            Self::NewSession => "F4",
            Self::Summary => "F8",
            Self::Mic => "F9",
            Self::Language => "F10",
            Self::Clear => "Ctrl+L",
            Self::Notes => "n",
            Self::Reply => "Enter",
            Self::Say => "i",
            Self::Save => "Ctrl+S",
            Self::Settings => "F1",
            Self::RangeSummary => "Shift+F8",
            Self::Memo => "m",
            Self::Pin => "k",
        }
    }

    /// Parses a `tui.json` `"keys"` action name.
    #[must_use]
    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim() {
            "record" => Some(Self::Record),
            "mode" => Some(Self::Mode),
            "new_session" => Some(Self::NewSession),
            "summary" => Some(Self::Summary),
            "mic" => Some(Self::Mic),
            "language" => Some(Self::Language),
            "clear" => Some(Self::Clear),
            "notes" => Some(Self::Notes),
            "reply" => Some(Self::Reply),
            "say" => Some(Self::Say),
            "save" => Some(Self::Save),
            "settings" => Some(Self::Settings),
            "range_summary" => Some(Self::RangeSummary),
            "memo" => Some(Self::Memo),
            "pin" => Some(Self::Pin),
            _ => None,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Record => 0,
            Self::Mode => 1,
            Self::NewSession => 2,
            Self::Summary => 3,
            Self::Mic => 4,
            Self::Language => 5,
            Self::Clear => 6,
            Self::Notes => 7,
            Self::Reply => 8,
            Self::Say => 9,
            Self::Save => 10,
            Self::Settings => 11,
            Self::RangeSummary => 12,
            Self::Memo => 13,
            Self::Pin => 14,
        }
    }

    const fn is_global(self) -> bool {
        matches!(
            self,
            Self::Record
                | Self::Mode
                | Self::NewSession
                | Self::Summary
                | Self::Mic
                | Self::Settings
        )
    }

    pub(crate) fn from_binding_id(id: BindingId) -> Option<Self> {
        match id {
            BindingId::Global(GlobalBinding::Record) => Some(Self::Record),
            BindingId::Global(GlobalBinding::CycleMode) => Some(Self::Mode),
            BindingId::Global(GlobalBinding::NewSession) => Some(Self::NewSession),
            BindingId::Global(GlobalBinding::Summary) => Some(Self::Summary),
            BindingId::Global(GlobalBinding::CycleMic) => Some(Self::Mic),
            BindingId::Global(GlobalBinding::Settings) => Some(Self::Settings),
            BindingId::Live(LiveBinding::LangPanel) => Some(Self::Language),
            BindingId::Live(LiveBinding::Clear) => Some(Self::Clear),
            BindingId::Live(LiveBinding::NotesPane) => Some(Self::Notes),
            BindingId::Live(LiveBinding::Reply | LiveBinding::RetryReply) => Some(Self::Reply),
            BindingId::Live(LiveBinding::Say) => Some(Self::Say),
            BindingId::Live(LiveBinding::SavePanel)
            | BindingId::RangeSummary(RangeSummaryBinding::Save) => Some(Self::Save),
            BindingId::Live(LiveBinding::RangeSummary)
            | BindingId::RangeSummary(RangeSummaryBinding::ToggleOrRetry) => {
                Some(Self::RangeSummary)
            }
            BindingId::Live(LiveBinding::Memo) => Some(Self::Memo),
            BindingId::Live(LiveBinding::Pin) => Some(Self::Pin),
            _ => None,
        }
    }

    fn active_contexts(self) -> &'static [KeyContext] {
        const GLOBAL_INHERITORS: &[KeyContext] = &[
            KeyContext::Global,
            KeyContext::LiveIdle,
            KeyContext::LiveRecordOnly,
            KeyContext::LiveReplyOpen,
            KeyContext::LiveReplyGenerating,
            KeyContext::LiveSay,
            KeyContext::LiveMemo,
            KeyContext::Sessions,
            KeyContext::Player,
        ];
        const LIVE_ALL: &[KeyContext] = &[
            KeyContext::LiveIdle,
            KeyContext::LiveRecordOnly,
            KeyContext::LiveReplyOpen,
            KeyContext::LiveReplyGenerating,
        ];
        const LIVE_SAVE: &[KeyContext] = &[
            KeyContext::LiveIdle,
            KeyContext::LiveRecordOnly,
            KeyContext::LiveReplyOpen,
            KeyContext::LiveReplyGenerating,
            KeyContext::RangeSummary,
        ];
        const LIVE_RANGE_SUMMARY: &[KeyContext] = &[
            KeyContext::LiveIdle,
            KeyContext::LiveRecordOnly,
            KeyContext::LiveReplyOpen,
            KeyContext::LiveReplyGenerating,
            KeyContext::RangeSummary,
            KeyContext::RangeSummaryFailed,
        ];
        const LIVE_REPLY: &[KeyContext] = &[KeyContext::LiveIdle, KeyContext::LiveReplyOpen];

        match self {
            Self::Record
            | Self::Mode
            | Self::NewSession
            | Self::Summary
            | Self::Mic
            | Self::Settings => GLOBAL_INHERITORS,
            Self::Language | Self::Clear | Self::Notes | Self::Say | Self::Memo | Self::Pin => {
                LIVE_ALL
            }
            Self::Save => LIVE_SAVE,
            Self::RangeSummary => LIVE_RANGE_SUMMARY,
            Self::Reply => LIVE_REPLY,
        }
    }

    fn default_keys(self) -> &'static [KeyMatch] {
        let (ctx, id) = match self {
            Self::Record => (KeyContext::Global, BindingId::Global(GlobalBinding::Record)),
            Self::Mode => (
                KeyContext::Global,
                BindingId::Global(GlobalBinding::CycleMode),
            ),
            Self::NewSession => (
                KeyContext::Global,
                BindingId::Global(GlobalBinding::NewSession),
            ),
            Self::Summary => (
                KeyContext::Global,
                BindingId::Global(GlobalBinding::Summary),
            ),
            Self::Mic => (
                KeyContext::Global,
                BindingId::Global(GlobalBinding::CycleMic),
            ),
            Self::Settings => (
                KeyContext::Global,
                BindingId::Global(GlobalBinding::Settings),
            ),
            Self::Language => (
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::LangPanel),
            ),
            Self::Clear => (KeyContext::LiveIdle, BindingId::Live(LiveBinding::Clear)),
            Self::Notes => (
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::NotesPane),
            ),
            Self::Reply => (KeyContext::LiveIdle, BindingId::Live(LiveBinding::Reply)),
            Self::Say => (KeyContext::LiveIdle, BindingId::Live(LiveBinding::Say)),
            Self::Save => (
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::SavePanel),
            ),
            Self::RangeSummary => (
                KeyContext::LiveIdle,
                BindingId::Live(LiveBinding::RangeSummary),
            ),
            Self::Memo => (KeyContext::LiveIdle, BindingId::Live(LiveBinding::Memo)),
            Self::Pin => (KeyContext::LiveIdle, BindingId::Live(LiveBinding::Pin)),
        };
        keymap::find_binding(ctx, id).map_or(&[], |b| b.keys)
    }

    const fn display_label(self) -> &'static str {
        match self {
            Self::Record => "Record",
            Self::Mode => "Mode",
            Self::NewSession => "New",
            Self::Summary => "Summary",
            Self::Mic => "Mic",
            Self::Language => "Lang",
            Self::Clear => "Clear",
            Self::Notes => "Notes",
            Self::Reply => "Reply",
            Self::Say => "Say",
            Self::Save => "Save",
            Self::Settings => "Settings",
            Self::RangeSummary => "Summarize",
            Self::Memo => "Memo",
            Self::Pin => "Pin",
        }
    }
}

/// Static key specification resolved from a valid `"keys"` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParsedKey {
    pub(crate) hint_key: &'static str,
    pub(crate) keys: &'static [KeyMatch],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeySpecError {
    /// Recognized fixed/non-rebindable key (e.g. `Tab`, `Esc`, `Enter`, `Space`) so conflict
    /// diagnostics can name the owning action when applicable.
    Reserved(KeyMatch),
    /// Unsupported or malformed key syntax.
    Unsupported,
}

macro_rules! f_entries {
    ($mod_match:expr, $(($idx:expr, $label:expr)),* $(,)?) => {
        [
            $(
                ParsedKey {
                    hint_key: $label,
                    keys: &[KeyMatch::new(KeyCode::F($idx), $mod_match)],
                },
            )*
        ]
    };
}

const F_KEYS: [ParsedKey; 12] = f_entries!(
    ModMatch::NoCtrlAltNoShift,
    (1, "F1"),
    (2, "F2"),
    (3, "F3"),
    (4, "F4"),
    (5, "F5"),
    (6, "F6"),
    (7, "F7"),
    (8, "F8"),
    (9, "F9"),
    (10, "F10"),
    (11, "F11"),
    (12, "F12"),
);

const SHIFT_F_KEYS: [ParsedKey; 12] = f_entries!(
    ModMatch::ShiftNoCtrlAlt,
    (1, "Shift+F1"),
    (2, "Shift+F2"),
    (3, "Shift+F3"),
    (4, "Shift+F4"),
    (5, "Shift+F5"),
    (6, "Shift+F6"),
    (7, "Shift+F7"),
    (8, "Shift+F8"),
    (9, "Shift+F9"),
    (10, "Shift+F10"),
    (11, "Shift+F11"),
    (12, "Shift+F12"),
);

macro_rules! letter_entries {
    ($mod_match:expr, $(($lo:expr, $hi:expr, $jamo:expr, $label:expr)),* $(,)?) => {
        [
            $(
                ParsedKey {
                    hint_key: $label,
                    keys: &[
                        KeyMatch::new(KeyCode::Char($lo), $mod_match),
                        KeyMatch::new(KeyCode::Char($hi), $mod_match),
                        KeyMatch::new(KeyCode::Char($jamo), $mod_match),
                    ],
                },
            )*
        ]
    };
}

// hangul-ok-begin: Korean 2-beolsik IME key alias table matching existing q/l/r/n aliases (split-plan 5.1)
const LETTER_KEYS: [ParsedKey; 26] = letter_entries!(
    ModMatch::NoCtrlAlt,
    ('a', 'A', 'ㅁ', "a"),
    ('b', 'B', 'ㅠ', "b"),
    ('c', 'C', 'ㅊ', "c"),
    ('d', 'D', 'ㅇ', "d"),
    ('e', 'E', 'ㄷ', "e"),
    ('f', 'F', 'ㄹ', "f"),
    ('g', 'G', 'ㅎ', "g"),
    ('h', 'H', 'ㅗ', "h"),
    ('i', 'I', 'ㅑ', "i"),
    ('j', 'J', 'ㅓ', "j"),
    ('k', 'K', 'ㅏ', "k"),
    ('l', 'L', 'ㅣ', "l"),
    ('m', 'M', 'ㅡ', "m"),
    ('n', 'N', 'ㅜ', "n"),
    ('o', 'O', 'ㅐ', "o"),
    ('p', 'P', 'ㅔ', "p"),
    ('q', 'Q', 'ㅂ', "q"),
    ('r', 'R', 'ㄱ', "r"),
    ('s', 'S', 'ㄴ', "s"),
    ('t', 'T', 'ㅅ', "t"),
    ('u', 'U', 'ㅕ', "u"),
    ('v', 'V', 'ㅍ', "v"),
    ('w', 'W', 'ㅈ', "w"),
    ('x', 'X', 'ㅌ', "x"),
    ('y', 'Y', 'ㅛ', "y"),
    ('z', 'Z', 'ㅋ', "z"),
);

const CTRL_LETTER_KEYS: [ParsedKey; 26] = letter_entries!(
    ModMatch::CtrlNoAlt,
    ('a', 'A', 'ㅁ', "Ctrl+A"),
    ('b', 'B', 'ㅠ', "Ctrl+B"),
    ('c', 'C', 'ㅊ', "Ctrl+C"),
    ('d', 'D', 'ㅇ', "Ctrl+D"),
    ('e', 'E', 'ㄷ', "Ctrl+E"),
    ('f', 'F', 'ㄹ', "Ctrl+F"),
    ('g', 'G', 'ㅎ', "Ctrl+G"),
    ('h', 'H', 'ㅗ', "Ctrl+H"),
    ('i', 'I', 'ㅑ', "Ctrl+I"),
    ('j', 'J', 'ㅓ', "Ctrl+J"),
    ('k', 'K', 'ㅏ', "Ctrl+K"),
    ('l', 'L', 'ㅣ', "Ctrl+L"),
    ('m', 'M', 'ㅡ', "Ctrl+M"),
    ('n', 'N', 'ㅜ', "Ctrl+N"),
    ('o', 'O', 'ㅐ', "Ctrl+O"),
    ('p', 'P', 'ㅔ', "Ctrl+P"),
    ('q', 'Q', 'ㅂ', "Ctrl+Q"),
    ('r', 'R', 'ㄱ', "Ctrl+R"),
    ('s', 'S', 'ㄴ', "Ctrl+S"),
    ('t', 'T', 'ㅅ', "Ctrl+T"),
    ('u', 'U', 'ㅕ', "Ctrl+U"),
    ('v', 'V', 'ㅍ', "Ctrl+V"),
    ('w', 'W', 'ㅈ', "Ctrl+W"),
    ('x', 'X', 'ㅌ', "Ctrl+X"),
    ('y', 'Y', 'ㅛ', "Ctrl+Y"),
    ('z', 'Z', 'ㅋ', "Ctrl+Z"),
);
// hangul-ok-end

macro_rules! digit_entries {
    ($(($ch:expr, $label:expr)),* $(,)?) => {
        [
            $(
                ParsedKey {
                    hint_key: $label,
                    keys: &[KeyMatch::new(KeyCode::Char($ch), ModMatch::NoCtrlAlt)],
                },
            )*
        ]
    };
}

const DIGIT_KEYS: [ParsedKey; 10] = digit_entries!(
    ('0', "0"),
    ('1', "1"),
    ('2', "2"),
    ('3', "3"),
    ('4', "4"),
    ('5', "5"),
    ('6', "6"),
    ('7', "7"),
    ('8', "8"),
    ('9', "9"),
);

/// Returns the Korean 2-beolsik jamo on the same physical key as ASCII letter `ch`.
#[must_use]
pub fn korean_jamo_for_ascii_letter(ch: char) -> Option<char> {
    if !ch.is_ascii_alphabetic() {
        return None;
    }
    let idx = (ch.to_ascii_lowercase() as u8 - b'a') as usize;
    match LETTER_KEYS[idx].keys[2].code {
        KeyCode::Char(jamo) => Some(jamo),
        _ => None,
    }
}

fn parse_fn_index(raw: &str) -> Option<usize> {
    let rest = raw.strip_prefix('f').or_else(|| raw.strip_prefix('F'))?;
    if rest.is_empty() || rest.starts_with('0') || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: usize = rest.parse().ok()?;
    (1..=12).contains(&n).then_some(n - 1)
}

fn parse_key_spec(raw: &str) -> Result<ParsedKey, KeySpecError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(KeySpecError::Unsupported);
    }

    if let Some(idx) = parse_fn_index(trimmed) {
        return Ok(F_KEYS[idx]);
    }

    if let Some((prefix, rest)) = trimmed.split_once('+') {
        if prefix.eq_ignore_ascii_case("shift") {
            if let Some(idx) = parse_fn_index(rest) {
                return Ok(SHIFT_F_KEYS[idx]);
            }
            if rest.eq_ignore_ascii_case("tab") {
                return Err(KeySpecError::Reserved(KeyMatch::new(
                    KeyCode::Tab,
                    ModMatch::ShiftNoCtrlAlt,
                )));
            }
            return Err(KeySpecError::Unsupported);
        }
        if prefix.eq_ignore_ascii_case("ctrl") {
            let mut chars = rest.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if ch.is_ascii_alphabetic() {
                    let idx = (ch.to_ascii_lowercase() as u8 - b'a') as usize;
                    return Ok(CTRL_LETTER_KEYS[idx]);
                }
            }
            return Err(KeySpecError::Unsupported);
        }
        return Err(KeySpecError::Unsupported);
    }

    let mut chars = trimmed.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii_alphabetic() {
            let idx = (ch.to_ascii_lowercase() as u8 - b'a') as usize;
            return Ok(LETTER_KEYS[idx]);
        }
        if ch.is_ascii_digit() {
            let idx = (ch as u8 - b'0') as usize;
            return Ok(DIGIT_KEYS[idx]);
        }
        return Err(KeySpecError::Unsupported);
    }

    if trimmed.eq_ignore_ascii_case("tab") {
        return Err(KeySpecError::Reserved(KeyMatch::new(
            KeyCode::Tab,
            ModMatch::NoCtrlAltNoShift,
        )));
    }
    if trimmed.eq_ignore_ascii_case("esc") {
        return Err(KeySpecError::Reserved(KeyMatch::new(
            KeyCode::Esc,
            ModMatch::NoCtrlAlt,
        )));
    }
    if trimmed.eq_ignore_ascii_case("enter") {
        return Err(KeySpecError::Reserved(KeyMatch::new(
            KeyCode::Enter,
            ModMatch::NoCtrlAlt,
        )));
    }
    if trimmed.eq_ignore_ascii_case("space") {
        return Err(KeySpecError::Reserved(KeyMatch::new(
            KeyCode::Char(' '),
            ModMatch::NoCtrlAlt,
        )));
    }

    Err(KeySpecError::Unsupported)
}

pub(crate) fn key_matches_overlap(a: KeyMatch, b: KeyMatch) -> bool {
    if a.code != b.code {
        return false;
    }
    const PROBE_MODS: [KeyModifiers; 4] = [
        KeyModifiers::NONE,
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::CONTROL.union(KeyModifiers::SHIFT),
    ];
    PROBE_MODS
        .iter()
        .any(|&m| a.mods.matches(m) && b.mods.matches(m))
}

fn slices_overlap(a: &[KeyMatch], b: &[KeyMatch]) -> bool {
    a.iter()
        .any(|&ka| b.iter().any(|&kb| key_matches_overlap(ka, kb)))
}

fn binding_display_name(b: &Binding) -> &'static str {
    let trimmed = b.hint_label.trim();
    if !trimmed.is_empty() {
        return trimmed;
    }
    match b.id {
        BindingId::Live(
            LiveBinding::ReplyCopy1 | LiveBinding::ReplyCopy2 | LiveBinding::ReplyCopy3,
        ) => "Copy",
        BindingId::Live(LiveBinding::FocusTranslation | LiveBinding::FocusNotes) => "Focus",
        BindingId::Live(
            LiveBinding::ScrollLineUp
            | LiveBinding::ScrollPageUp
            | LiveBinding::ScrollLineDown
            | LiveBinding::ScrollPageDown
            | LiveBinding::Home
            | LiveBinding::End,
        ) => "Scroll",
        _ => b.hint_key,
    }
}

fn find_fixed_conflict(action: RebindableAction, keys: &[KeyMatch]) -> Option<&'static str> {
    const CTRL_C_KEYS: &[KeyMatch] = &[
        KeyMatch::new(KeyCode::Char('c'), ModMatch::CtrlNoAlt),
        KeyMatch::new(KeyCode::Char('C'), ModMatch::CtrlNoAlt),
    ];
    if slices_overlap(keys, CTRL_C_KEYS) {
        return Some("Copy");
    }

    // Check fixed (non-rebindable) Global bindings first so Tab/Shift+Tab/q report consistently.
    for b in GLOBAL_BINDINGS {
        if RebindableAction::from_binding_id(b.id).is_none() && slices_overlap(keys, b.keys) {
            return Some(binding_display_name(b));
        }
    }

    // Check fixed (non-rebindable) bindings in every context where `action` is active.
    for &ctx in action.active_contexts() {
        if ctx == KeyContext::Global {
            continue;
        }
        for b in keymap::bindings(ctx) {
            if RebindableAction::from_binding_id(b.id).is_none() && slices_overlap(keys, b.keys) {
                return Some(binding_display_name(b));
            }
        }
    }
    None
}

fn actions_share_context(a: RebindableAction, b: RebindableAction) -> bool {
    if a.is_global() || b.is_global() {
        return true;
    }
    a.active_contexts()
        .iter()
        .any(|ctx| b.active_contexts().contains(ctx))
}

fn build_overridden_table(
    base: &'static [Binding],
    overrides: &[Option<ParsedKey>; RebindableAction::COUNT],
) -> Option<Vec<Binding>> {
    let any_changed = base.iter().any(|b| {
        RebindableAction::from_binding_id(b.id)
            .and_then(|act| overrides[act.index()])
            .is_some()
    });
    if !any_changed {
        return None;
    }
    let table = base
        .iter()
        .map(|b| {
            let mut copy = *b;
            if let Some(parsed) =
                RebindableAction::from_binding_id(b.id).and_then(|act| overrides[act.index()])
            {
                copy.keys = parsed.keys;
                copy.hint_key = parsed.hint_key;
            }
            copy
        })
        .collect();
    Some(table)
}

/// Result of resolving `tui.json`'s `"keys"` map into a [`RuntimeKeymap`] (`split-plan` 5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapLoadResult {
    /// Active keymap built once at startup (default bindings plus valid overrides).
    pub keymap: RuntimeKeymap,
    /// User-facing notices for any ignored `"keys"` entries.
    pub notices: Vec<String>,
}

/// Startup-resolved runtime keymap: borrows static default tables when unmodified and allocates
/// overridden context tables once at startup (zero per-frame allocations, `split-plan` 5.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeKeymap {
    overrides: [Option<ParsedKey>; RebindableAction::COUNT],
    global: Option<Vec<Binding>>,
    live_idle: Option<Vec<Binding>>,
    live_record_only: Option<Vec<Binding>>,
    live_reply_open: Option<Vec<Binding>>,
    live_reply_generating: Option<Vec<Binding>>,
    range_summary: Option<Vec<Binding>>,
    range_summary_failed: Option<Vec<Binding>>,
}

/// Compile-time default keymap with zero heap allocations.
pub(crate) static DEFAULT_KEYMAP: RuntimeKeymap = RuntimeKeymap::new_default();

fn collect_candidate_overrides(
    overrides: &BTreeMap<String, String>,
    notices: &mut Vec<String>,
) -> BTreeMap<RebindableAction, (String, ParsedKey)> {
    let mut candidates: BTreeMap<RebindableAction, (String, ParsedKey)> = BTreeMap::new();
    for (raw_action, raw_key) in overrides {
        let Some(action) = RebindableAction::from_name(raw_action) else {
            notices.push(format!(
                "Key setting ignored: {raw_action} (unknown action)"
            ));
            continue;
        };
        if action == RebindableAction::Reply && raw_key.trim().eq_ignore_ascii_case("enter") {
            continue;
        }
        let parsed = match parse_key_spec(raw_key) {
            Ok(spec) => spec,
            Err(KeySpecError::Reserved(km)) => {
                if let Some(owner) = find_fixed_conflict(action, &[km]) {
                    notices.push(format!(
                        "Key setting ignored: {} = \"{raw_key}\" (already used by {owner})",
                        action.name()
                    ));
                } else {
                    notices.push(format!(
                        "Key setting ignored: {} = \"{raw_key}\" (unsupported key)",
                        action.name()
                    ));
                }
                continue;
            }
            Err(KeySpecError::Unsupported) => {
                notices.push(format!(
                    "Key setting ignored: {} = \"{raw_key}\" (unsupported key)",
                    action.name()
                ));
                continue;
            }
        };

        if let Some(owner) = find_fixed_conflict(action, parsed.keys) {
            notices.push(format!(
                "Key setting ignored: {} = \"{raw_key}\" (already used by {owner})",
                action.name()
            ));
            continue;
        }
        candidates.insert(action, (raw_key.clone(), parsed));
    }
    candidates
}

fn reject_pairwise_conflicts(
    candidates: &mut BTreeMap<RebindableAction, (String, ParsedKey)>,
    notices: &mut Vec<String>,
) {
    let mut pairwise_conflicts: BTreeMap<RebindableAction, RebindableAction> = BTreeMap::new();
    let cand_list: Vec<(RebindableAction, ParsedKey)> =
        candidates.iter().map(|(&a, (_, p))| (a, *p)).collect();
    for (i, &(a1, p1)) in cand_list.iter().enumerate() {
        for &(a2, p2) in &cand_list[i + 1..] {
            if actions_share_context(a1, a2) && slices_overlap(p1.keys, p2.keys) {
                pairwise_conflicts.entry(a1).or_insert(a2);
                pairwise_conflicts.entry(a2).or_insert(a1);
            }
        }
    }
    for (act, other) in pairwise_conflicts {
        if let Some((raw_key, _)) = candidates.remove(&act) {
            notices.push(format!(
                "Key setting ignored: {} = \"{raw_key}\" (conflicts with {})",
                act.name(),
                other.name()
            ));
        }
    }
}

fn reject_default_conflicts(
    candidates: &mut BTreeMap<RebindableAction, (String, ParsedKey)>,
    notices: &mut Vec<String>,
) {
    loop {
        let mut to_remove: Vec<(RebindableAction, &'static str)> = Vec::new();
        let active_overrides: BTreeSet<RebindableAction> = candidates.keys().copied().collect();
        for (&act, (_, parsed)) in candidates.iter() {
            for other in RebindableAction::ALL {
                if other == act || active_overrides.contains(&other) {
                    continue;
                }
                if actions_share_context(act, other)
                    && slices_overlap(parsed.keys, other.default_keys())
                {
                    to_remove.push((act, other.display_label()));
                    break;
                }
            }
        }
        if to_remove.is_empty() {
            break;
        }
        for (act, owner) in to_remove {
            if let Some((raw_key, _)) = candidates.remove(&act) {
                notices.push(format!(
                    "Key setting ignored: {} = \"{raw_key}\" (already used by {owner})",
                    act.name()
                ));
            }
        }
    }
}

impl RuntimeKeymap {
    /// Constructs the default keymap with zero heap allocations.
    #[must_use]
    pub const fn new_default() -> Self {
        Self {
            overrides: [None; RebindableAction::COUNT],
            global: None,
            live_idle: None,
            live_record_only: None,
            live_reply_open: None,
            live_reply_generating: None,
            range_summary: None,
            range_summary_failed: None,
        }
    }

    /// Validates `overrides` from `tui.json`'s `"keys"` object and builds a [`RuntimeKeymap`].
    #[must_use]
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> KeymapLoadResult {
        if overrides.is_empty() {
            return KeymapLoadResult {
                keymap: Self::new_default(),
                notices: Vec::new(),
            };
        }

        let mut notices = Vec::new();
        let mut candidates = collect_candidate_overrides(overrides, &mut notices);
        reject_pairwise_conflicts(&mut candidates, &mut notices);
        reject_default_conflicts(&mut candidates, &mut notices);

        let mut slots = [None; RebindableAction::COUNT];
        for (act, (_, parsed)) in candidates {
            slots[act.index()] = Some(parsed);
        }

        let keymap = Self {
            overrides: slots,
            global: build_overridden_table(GLOBAL_BINDINGS, &slots),
            live_idle: build_overridden_table(keymap::bindings(KeyContext::LiveIdle), &slots),
            live_record_only: build_overridden_table(
                keymap::bindings(KeyContext::LiveRecordOnly),
                &slots,
            ),
            live_reply_open: build_overridden_table(
                keymap::bindings(KeyContext::LiveReplyOpen),
                &slots,
            ),
            live_reply_generating: build_overridden_table(
                keymap::bindings(KeyContext::LiveReplyGenerating),
                &slots,
            ),
            range_summary: build_overridden_table(
                keymap::bindings(KeyContext::RangeSummary),
                &slots,
            ),
            range_summary_failed: build_overridden_table(
                keymap::bindings(KeyContext::RangeSummaryFailed),
                &slots,
            ),
        };
        KeymapLoadResult { keymap, notices }
    }

    /// Returns the active binding slice for `ctx` (zero allocation).
    #[must_use]
    pub(crate) fn bindings(&self, ctx: KeyContext) -> &[Binding] {
        match ctx {
            KeyContext::Global => self.global.as_deref().unwrap_or(GLOBAL_BINDINGS),
            KeyContext::LiveIdle => self
                .live_idle
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            KeyContext::LiveRecordOnly => self
                .live_record_only
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            KeyContext::LiveReplyOpen => self
                .live_reply_open
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            KeyContext::LiveReplyGenerating => self
                .live_reply_generating
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            KeyContext::RangeSummary => self
                .range_summary
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            KeyContext::RangeSummaryFailed => self
                .range_summary_failed
                .as_deref()
                .unwrap_or_else(|| keymap::bindings(ctx)),
            _ => keymap::bindings(ctx),
        }
    }

    /// Looks up the first active [`Binding`] in `ctx` matching `key`.
    #[must_use]
    pub(crate) fn lookup(&self, ctx: KeyContext, key: &KeyEvent) -> Option<&Binding> {
        self.bindings(ctx)
            .iter()
            .find(|b| b.keys.iter().any(|km| km.matches(key)))
    }

    /// Resolves a [`BindingId`] in `ctx`, consulting active `Global` bindings when inherited.
    #[must_use]
    pub(crate) fn find_binding(&self, ctx: KeyContext, id: BindingId) -> Option<&Binding> {
        if let Some(b) = self.bindings(ctx).iter().find(|b| b.id == id) {
            return Some(b);
        }
        if ctx.inherits_global() {
            return self
                .bindings(KeyContext::Global)
                .iter()
                .find(|b| b.id == id);
        }
        None
    }

    /// Returns the active click [`HitTarget`] for `id` in `ctx`.
    #[must_use]
    pub(crate) fn click_target(&self, ctx: KeyContext, id: BindingId) -> Option<HitTarget> {
        self.find_binding(ctx, id).and_then(Binding::click_target)
    }

    /// Returns the active display label for `action` (rebound key or default).
    #[must_use]
    pub fn active_key_label(&self, action: RebindableAction) -> &'static str {
        self.overrides[action.index()].map_or(action.default_key(), |p| p.hint_key)
    }
}

/// Formats the `rtt --keys` output showing active bindings, defaults, and any notices (`split-plan` 5.3).
#[must_use]
pub fn format_keys_report(keymap: &RuntimeKeymap, notices: &[String]) -> String {
    let mut out = String::from("Active key bindings (tui.json \"keys\"):\n\n");
    out.push_str("  Action        Key         Default\n");
    for action in RebindableAction::ALL {
        let active = keymap.active_key_label(action);
        let default = action.default_key();
        let _ = writeln!(out, "  {:<13} {:<11} {}", action.name(), active, default);
    }
    if !notices.is_empty() {
        out.push_str("\nNotices:\n");
        for notice in notices {
            let _ = writeln!(out, "  {notice}");
        }
    }
    out
}

/// Loads `<data_dir>/tui.json`, validates `"keys"`, and formats the `rtt --keys` report.
#[must_use]
pub fn format_keys_for_data_dir(data_dir: &Path) -> String {
    let loaded = load_tui_config(data_dir);
    let resolved = RuntimeKeymap::from_overrides(&loaded.config.keys);
    let mut notices = loaded.notices;
    notices.extend(resolved.notices);
    format_keys_report(&resolved.keymap, &notices)
}

#[cfg(test)]
mod coach_tests {
    use super::*;

    #[test]
    fn coach_bindings_are_fixed_for_live_and_global_overrides() {
        for action in ["notes", "record", "reply"] {
            for key in ["F6", "c"] {
                let result =
                    RuntimeKeymap::from_overrides(&BTreeMap::from([(action.into(), key.into())]));
                assert_eq!(result.notices.len(), 1);
                assert!(result.notices[0].contains("Coach"), "{:?}", result.notices);
            }
        }
        let alias = KeyMatch::new(KeyCode::Char('ㅊ'), ModMatch::NoCtrlAlt);
        assert_eq!(
            find_fixed_conflict(RebindableAction::Reply, &[alias]),
            Some("Coach")
        );
    }
}
