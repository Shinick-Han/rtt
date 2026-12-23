//! Live Captions "Include microphone audio" UIA control state machine (`lc-mic get` / `set`).
//!
//! Navigation path: `SettingsButton` (Invoke) -> one submenu (Expand) -> microphone item (Toggle).
//! - Windows 11 26H2: `AudioSourceMenuFlyoutSubItem` -> `MicrophoneMenuFlyoutItem`.
//! - Windows 11 25H2 (P-1 dump): `PreferencesButton` -> `MicrophoneMenuFlyoutItem`.
//! - Older menu layout in newer builds: `PreferencesButton` / `PreferencesMenuFlyoutSubItem` ->
//!   `LegacyMicrophoneMenuFlyoutItem`.
//!
//! Lookup always prefers exact `AutomationId`, falling back to localized Korean/English `Name`s
//! while strictly ignoring `CaptionsScrollViewer` and caption text subtrees.

use std::fmt;
use std::time::{Duration, Instant};

use crate::tree::{
    is_caption_text_automation_id, is_redacted_subtree_automation_id, resolve_locator,
    ActivationKind, ExpandKind, MatchTier, NodeLocator, ToggleKind, UiNode, WindowTreeSnapshot,
};

/// `AutomationId` and localized fallback names for the Live Captions Settings button.
pub const SETTINGS_AUTOMATION_ID: &str = "SettingsButton";
/// Localized fallback names for the Live Captions Settings button (Korean + English).
pub const SETTINGS_NAMES: &[&str] = &["설정", "Settings"];

/// `AutomationId` of the Audio source submenu item that holds the microphone item since 26H2.
pub const AUDIO_SOURCE_AUTOMATION_ID: &str = "AudioSourceMenuFlyoutSubItem";
/// Localized fallback names for the Audio source submenu item (Korean + English).
pub const AUDIO_SOURCE_NAMES: &[&str] = &["오디오 원본", "Audio source"];

/// `AutomationId` and localized fallback names for the Preferences submenu item.
pub const PREFERENCES_AUTOMATION_ID: &str = "PreferencesButton";
/// Localized fallback names for the Preferences submenu item (Korean + English).
pub const PREFERENCES_NAMES: &[&str] = &["기본 설정", "Preferences"];

/// `AutomationId` and localized fallback names for the "Include microphone audio" toggle item.
pub const MICROPHONE_AUTOMATION_ID: &str = "MicrophoneMenuFlyoutItem";
/// Localized fallback names for the "Include microphone audio" toggle item (Korean + English).
pub const MICROPHONE_NAMES: &[&str] = &["마이크 오디오 포함", "Include microphone audio"];

/// How long Preferences must stay the only visible submenu before it is chosen, because
/// `AudioSourceMenuFlyoutSubItem` can appear shortly after it.
const SUBMENU_PREFS_SETTLE: Duration = Duration::from_millis(80);

/// `AutomationId` of the optional Live Captions microphone error TeachingTip (diagnostic only).
pub const MICROPHONE_ERROR_TIP_AUTOMATION_ID: &str = "MicrophoneErrorTip";

/// Strategy used to temporarily reveal a minimized Live Captions window so XAML flyouts can open
/// without stealing keyboard focus (`SetForegroundWindow` is never used).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HideStrategy {
    /// Temporarily restore in place with `SW_SHOWNOACTIVATE`, then re-minimize.
    #[default]
    Restore,
    /// Move normal bounds off-screen and reveal with `SW_SHOWNOACTIVATE`, then restore normal
    /// bounds and re-minimize.
    Offscreen,
}

impl HideStrategy {
    /// Parses `"restore"` or `"offscreen"`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "restore" => Some(Self::Restore),
            "offscreen" => Some(Self::Offscreen),
            _ => None,
        }
    }

    /// Canonical CLI string for this strategy.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Restore => "restore",
            Self::Offscreen => "offscreen",
        }
    }
}

impl fmt::Display for HideStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Target element matcher supporting `AutomationId`-first with localized Korean/English `Name` fallback.
#[derive(Debug, Clone, Copy)]
pub struct TargetSpec<'a> {
    /// Accepted UIA `AutomationId`s; the first one names this target in error messages.
    pub automation_ids: &'a [&'a str],
    /// Fallback exact `Name` candidates (case-insensitive for ASCII).
    pub names: &'a [&'a str],
    /// Required pattern kind for this target.
    pub required_pattern: RequiredPattern,
}

/// Required UIA pattern on a matched target node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequiredPattern {
    /// Requires `InvokePattern` (`SettingsButton`).
    Invoke,
    /// Requires non-leaf `ExpandCollapsePattern` (Audio source / Preferences submenu).
    Expand,
    /// Requires `TogglePattern` (`MicrophoneMenuFlyoutItem`).
    Toggle,
}

/// Spec for locating the Settings button.
pub const SETTINGS_SPEC: TargetSpec<'static> = TargetSpec {
    automation_ids: &[SETTINGS_AUTOMATION_ID],
    names: SETTINGS_NAMES,
    required_pattern: RequiredPattern::Invoke,
};

/// Spec for locating the Audio source submenu item.
pub const AUDIO_SOURCE_SPEC: TargetSpec<'static> = TargetSpec {
    automation_ids: &[AUDIO_SOURCE_AUTOMATION_ID],
    names: AUDIO_SOURCE_NAMES,
    required_pattern: RequiredPattern::Expand,
};

/// Spec for locating the Preferences submenu item.
pub const PREFERENCES_SPEC: TargetSpec<'static> = TargetSpec {
    automation_ids: &[PREFERENCES_AUTOMATION_ID, "PreferencesMenuFlyoutSubItem"],
    names: PREFERENCES_NAMES,
    required_pattern: RequiredPattern::Expand,
};

/// Spec for locating the "Include microphone audio" toggle item.
pub const MICROPHONE_SPEC: TargetSpec<'static> = TargetSpec {
    automation_ids: &[MICROPHONE_AUTOMATION_ID, "LegacyMicrophoneMenuFlyoutItem"],
    names: MICROPHONE_NAMES,
    required_pattern: RequiredPattern::Toggle,
};

/// Result of `lc-mic get`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicGetOutcome {
    /// Current state of "Include microphone audio".
    pub enabled: bool,
    /// Diagnostic visibility of `MicrophoneErrorTip` (`true` when `IsOffscreen == false`).
    pub mic_error_tip_visible: bool,
    /// Total elapsed wall-clock time for the operation.
    pub elapsed: Duration,
}

/// Result of `lc-mic set on|off`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicSetOutcome {
    /// State observed before applying the change.
    pub before: bool,
    /// Verified state read back after applying the change.
    pub after: bool,
    /// Whether `Toggle()` was actually invoked.
    pub toggled: bool,
    /// Diagnostic visibility of `MicrophoneErrorTip` (`true` when `IsOffscreen == false`).
    pub mic_error_tip_visible: bool,
    /// Total elapsed wall-clock time for the operation.
    pub elapsed: Duration,
}

/// Backend abstraction enabling full unit testing of `get`/`set`, fallback matching, error
/// cleanup, and hidden-window reveal/restore sequences on fake UIA trees.
pub trait MicControlBackend {
    /// Returns `true` if the Live Captions window is currently minimized/hidden and needs
    /// temporary non-activating reveal so XAML flyouts can open.
    fn is_window_hidden(&self) -> bool;

    /// Temporarily reveals a hidden Live Captions window without stealing focus.
    fn reveal_for_menu(&mut self, strategy: HideStrategy) -> Result<(), String>;

    /// Re-hides a temporarily revealed Live Captions window back to its hidden state.
    fn rehide_after_menu(&mut self, strategy: HideStrategy);

    /// Captures a UIA tree snapshot of the main window and same-PID popup windows.
    fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String>;

    /// Activates an element via `Invoke` or `Expand`.
    fn activate(&mut self, locator: &NodeLocator) -> Result<(), String>;

    /// Invokes `TogglePattern::Toggle()` on the element located by `locator`.
    fn toggle(&mut self, locator: &NodeLocator) -> Result<(), String>;

    /// Polls until `predicate` matches a fresh snapshot or `timeout` elapses.
    fn wait_until(
        &mut self,
        timeout: Duration,
        predicate: &mut dyn FnMut(&WindowTreeSnapshot) -> bool,
    ) -> Result<WindowTreeSnapshot, String>;

    /// Closes all opened menus/popups (Esc + Collapse).
    fn close_menus(&mut self, depth: usize);
}

/// Finds the best node matching `spec` (`AutomationId` exact first, then localized exact `Name`),
/// searching popups before the main window and skipping redacted caption subtrees.
#[must_use]
pub fn find_spec_target(
    snapshot: &WindowTreeSnapshot,
    spec: &TargetSpec<'_>,
) -> Option<NodeLocator> {
    let mut best: Option<NodeLocator> = None;
    for (idx, popup) in snapshot.popups.iter().enumerate() {
        let mut path = Vec::new();
        search_spec_rec(popup, Some(idx), spec, &mut path, &mut best);
    }
    let mut main_path = Vec::new();
    search_spec_rec(&snapshot.main_window, None, spec, &mut main_path, &mut best);
    best
}

fn search_spec_rec(
    node: &UiNode,
    popup_index: Option<usize>,
    spec: &TargetSpec<'_>,
    path: &mut Vec<usize>,
    best: &mut Option<NodeLocator>,
) {
    if is_redacted_subtree_automation_id(&node.automation_id) {
        return;
    }

    if let Some(tier) = match_spec_node(node, spec) {
        if let Some(activation) = match_required_pattern(node, spec.required_pattern) {
            let is_better = best.as_ref().is_none_or(|cur| tier < cur.tier);
            if is_better {
                *best = Some(NodeLocator {
                    popup_index,
                    child_indices: path.clone(),
                    tier,
                    activation,
                });
            }
        }
    }

    for (idx, child) in node.children.iter().enumerate() {
        path.push(idx);
        search_spec_rec(child, popup_index, spec, path, best);
        path.pop();
    }
}

fn match_spec_node(node: &UiNode, spec: &TargetSpec<'_>) -> Option<MatchTier> {
    if is_caption_text_automation_id(&node.automation_id) {
        return None;
    }
    if !node.automation_id.is_empty() && spec.automation_ids.contains(&node.automation_id.as_str())
    {
        return Some(MatchTier::ExactAutomationId);
    }
    let name_trimmed = node.name.trim();
    if !name_trimmed.is_empty() {
        for &candidate in spec.names {
            if name_trimmed == candidate || name_trimmed.eq_ignore_ascii_case(candidate) {
                return Some(MatchTier::ExactName);
            }
        }
    }
    None
}

fn match_required_pattern(node: &UiNode, req: RequiredPattern) -> Option<ActivationKind> {
    match req {
        RequiredPattern::Invoke if node.patterns.invoke => Some(ActivationKind::Invoke),
        RequiredPattern::Expand
            if node
                .patterns
                .expand_collapse
                .is_some_and(|e| e != ExpandKind::LeafNode) =>
        {
            Some(ActivationKind::Expand)
        }
        RequiredPattern::Toggle if node.patterns.toggle.is_some() => Some(ActivationKind::Invoke),
        _ => None,
    }
}

/// Checks whether `MicrophoneErrorTip` is present and onscreen (`is_offscreen == false`).
///
/// Diagnostic signal only — never required for success/failure determination.
#[must_use]
pub fn is_mic_error_tip_visible(snapshot: &WindowTreeSnapshot) -> bool {
    fn check_rec(node: &UiNode) -> bool {
        if is_redacted_subtree_automation_id(&node.automation_id) {
            return false;
        }
        if node.automation_id == MICROPHONE_ERROR_TIP_AUTOMATION_ID && !node.is_offscreen {
            return true;
        }
        node.children.iter().any(check_rec)
    }

    check_rec(&snapshot.main_window) || snapshot.popups.iter().any(check_rec)
}

fn read_toggle_bool(snapshot: &WindowTreeSnapshot, locator: &NodeLocator) -> Result<bool, String> {
    let node = resolve_locator(snapshot, locator)
        .ok_or_else(|| "MicrophoneMenuFlyoutItem locator no longer resolves".to_string())?;
    match node.patterns.toggle {
        Some(ToggleKind::On) => Ok(true),
        Some(ToggleKind::Off) => Ok(false),
        Some(ToggleKind::Indeterminate) => {
            Err("MicrophoneMenuFlyoutItem ToggleState is Indeterminate".to_string())
        }
        None => Err("MicrophoneMenuFlyoutItem has no TogglePattern".to_string()),
    }
}

/// Picks the submenu to expand (Audio source before Preferences) and its representative ID.
fn find_mic_submenu(snapshot: &WindowTreeSnapshot) -> Option<(&'static str, NodeLocator)> {
    [&AUDIO_SOURCE_SPEC, &PREFERENCES_SPEC]
        .into_iter()
        .find_map(|spec| find_spec_target(snapshot, spec).map(|loc| (spec.automation_ids[0], loc)))
}

/// Opens `SettingsButton` -> Audio source (or Preferences) until the microphone item is present.
///
/// Returns `(snapshot, mic_locator, opened_depth)`. On error returns `(err_message, opened_depth)`
/// so the caller can still close any menus that were opened before the failure.
fn open_microphone_item(
    backend: &mut dyn MicControlBackend,
    wait_timeout: Duration,
) -> Result<(WindowTreeSnapshot, NodeLocator, usize), (String, usize)> {
    let mut opened_depth = 0usize;
    let mut snap = backend.snapshot().map_err(|e| (e, opened_depth))?;

    if let Some(mic_loc) = find_spec_target(&snap, &MICROPHONE_SPEC) {
        return Ok((snap, mic_loc, opened_depth));
    }

    // Step 1: Open SettingsMenuFlyout if no submenu is visible, then wait for the submenu choice.
    if find_spec_target(&snap, &AUDIO_SOURCE_SPEC).is_none() {
        if find_spec_target(&snap, &PREFERENCES_SPEC).is_none() {
            let settings_loc = find_spec_target(&snap, &SETTINGS_SPEC).ok_or_else(|| {
                (
                    "SettingsButton not found in Live Captions UIA tree".to_string(),
                    opened_depth,
                )
            })?;
            backend.activate(&settings_loc).map_err(|e| {
                (
                    format!("failed to invoke SettingsButton: {e}"),
                    opened_depth,
                )
            })?;
            opened_depth += 1;
        }

        let settle = wait_timeout.min(SUBMENU_PREFS_SETTLE);
        let mut prefs_first_seen: Option<Instant> = None;
        snap = backend
            .wait_until(wait_timeout, &mut |s| {
                if find_spec_target(s, &AUDIO_SOURCE_SPEC).is_some()
                    || find_spec_target(s, &MICROPHONE_SPEC).is_some()
                {
                    return true;
                }
                find_spec_target(s, &PREFERENCES_SPEC).is_some()
                    && prefs_first_seen.get_or_insert_with(Instant::now).elapsed() >= settle
            })
            .map_err(|e| (e, opened_depth))?;

        if let Some(mic_loc) = find_spec_target(&snap, &MICROPHONE_SPEC) {
            return Ok((snap, mic_loc, opened_depth));
        }
    }

    // Step 2: Expand the chosen submenu.
    let (submenu, submenu_loc) = find_mic_submenu(&snap).ok_or_else(|| {
        (
            "AudioSourceMenuFlyoutSubItem or PreferencesButton not found after invoking SettingsButton"
                .to_string(),
            opened_depth,
        )
    })?;
    backend
        .activate(&submenu_loc)
        .map_err(|e| (format!("failed to expand {submenu}: {e}"), opened_depth))?;
    opened_depth += 1;

    snap = backend
        .wait_until(wait_timeout, &mut |s| {
            find_spec_target(s, &MICROPHONE_SPEC).is_some()
        })
        .map_err(|e| (e, opened_depth))?;

    let mic_loc = find_spec_target(&snap, &MICROPHONE_SPEC).ok_or_else(|| {
        (
            format!("MicrophoneMenuFlyoutItem not found after expanding {submenu}"),
            opened_depth,
        )
    })?;

    Ok((snap, mic_loc, opened_depth))
}

/// Runs `lc-mic get`, always closing opened menus and re-hiding a temporarily revealed window.
pub fn run_mic_get(
    backend: &mut dyn MicControlBackend,
    strategy: HideStrategy,
    wait_timeout: Duration,
) -> Result<MicGetOutcome, String> {
    let started = Instant::now();
    let revealed = if backend.is_window_hidden() {
        backend.reveal_for_menu(strategy)?;
        true
    } else {
        false
    };

    let result = match open_microphone_item(backend, wait_timeout) {
        Ok((snap, mic_loc, opened_depth)) => {
            let state_res = read_toggle_bool(&snap, &mic_loc);
            let tip_visible = is_mic_error_tip_visible(&snap);
            if opened_depth > 0 {
                backend.close_menus(opened_depth);
            }
            state_res.map(|enabled| MicGetOutcome {
                enabled,
                mic_error_tip_visible: tip_visible,
                elapsed: started.elapsed(),
            })
        }
        Err((err, opened_depth)) => {
            if opened_depth > 0 {
                backend.close_menus(opened_depth);
            }
            Err(err)
        }
    };

    if revealed {
        backend.rehide_after_menu(strategy);
    }

    result
}

/// Runs `lc-mic set on|off`: reads current state, toggles ONLY when different, re-reads to verify,
/// and always closes opened menus and re-hides a temporarily revealed window even on error.
pub fn run_mic_set(
    backend: &mut dyn MicControlBackend,
    desired: bool,
    strategy: HideStrategy,
    wait_timeout: Duration,
) -> Result<MicSetOutcome, String> {
    let started = Instant::now();
    let revealed = if backend.is_window_hidden() {
        backend.reveal_for_menu(strategy)?;
        true
    } else {
        false
    };

    let result = run_mic_set_revealed(backend, desired, wait_timeout, started);

    if revealed {
        backend.rehide_after_menu(strategy);
    }

    result
}

fn run_mic_set_revealed(
    backend: &mut dyn MicControlBackend,
    desired: bool,
    wait_timeout: Duration,
    started: Instant,
) -> Result<MicSetOutcome, String> {
    let (snap, mic_loc, opened_depth) = match open_microphone_item(backend, wait_timeout) {
        Ok(ok) => ok,
        Err((err, depth)) => {
            if depth > 0 {
                backend.close_menus(depth);
            }
            return Err(err);
        }
    };

    let before = match read_toggle_bool(&snap, &mic_loc) {
        Ok(val) => val,
        Err(err) => {
            if opened_depth > 0 {
                backend.close_menus(opened_depth);
            }
            return Err(err);
        }
    };

    if before == desired {
        let tip_visible = is_mic_error_tip_visible(&snap);
        if opened_depth > 0 {
            backend.close_menus(opened_depth);
        }
        return Ok(MicSetOutcome {
            before,
            after: before,
            toggled: false,
            mic_error_tip_visible: tip_visible,
            elapsed: started.elapsed(),
        });
    }

    if let Err(err) = backend.toggle(&mic_loc) {
        if opened_depth > 0 {
            backend.close_menus(opened_depth);
        }
        return Err(format!("failed to toggle MicrophoneMenuFlyoutItem: {err}"));
    }

    // After Toggle(), WinUI ToggleMenuFlyoutItem may either stay open with updated ToggleState
    // or auto-close the flyout. Wait briefly for either the updated state or flyout dismissal.
    let settle_timeout = wait_timeout.min(Duration::from_millis(400));
    let post_snap = match backend.wait_until(settle_timeout, &mut |s| match find_spec_target(
        s,
        &MICROPHONE_SPEC,
    ) {
        Some(loc) => read_toggle_bool(s, &loc).is_ok_and(|v| v == desired),
        None => true,
    }) {
        Ok(s) => s,
        Err(err) => {
            if opened_depth > 0 {
                backend.close_menus(opened_depth);
            }
            return Err(format!("failed to read post-toggle snapshot: {err}"));
        }
    };

    // If the item is still open, read directly; otherwise reopen once to verify the persisted state.
    let (after, tip_visible, final_depth) =
        if let Some(loc) = find_spec_target(&post_snap, &MICROPHONE_SPEC) {
            let val = match read_toggle_bool(&post_snap, &loc) {
                Ok(v) => v,
                Err(err) => {
                    if opened_depth > 0 {
                        backend.close_menus(opened_depth);
                    }
                    return Err(err);
                }
            };
            (val, is_mic_error_tip_visible(&post_snap), opened_depth)
        } else {
            // Flyout auto-closed on toggle: reopen once to read back and verify.
            match open_microphone_item(backend, wait_timeout) {
                Ok((verify_snap, verify_loc, verify_depth)) => {
                    let val = match read_toggle_bool(&verify_snap, &verify_loc) {
                        Ok(v) => v,
                        Err(err) => {
                            if verify_depth > 0 {
                                backend.close_menus(verify_depth);
                            }
                            return Err(err);
                        }
                    };
                    (val, is_mic_error_tip_visible(&verify_snap), verify_depth)
                }
                Err((err, verify_depth)) => {
                    if verify_depth > 0 {
                        backend.close_menus(verify_depth);
                    }
                    return Err(format!("failed to verify toggled state: {err}"));
                }
            }
        };

    if final_depth > 0 {
        backend.close_menus(final_depth);
    }

    if after != desired {
        return Err(format!(
            "MicrophoneMenuFlyoutItem verification failed: expected {}, got {}",
            on_off(desired),
            on_off(after)
        ));
    }

    Ok(MicSetOutcome {
        before,
        after,
        toggled: true,
        mic_error_tip_visible: tip_visible,
        elapsed: started.elapsed(),
    })
}

/// Formats a boolean microphone state as `"on"` or `"off"`.
#[must_use]
pub const fn on_off(val: bool) -> &'static str {
    if val {
        "on"
    } else {
        "off"
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use crate::tree::{control_type_label, NodePatterns};

    use super::*;

    fn node(
        control_type_id: i32,
        aid: &str,
        name: &str,
        class_name: &str,
        patterns: NodePatterns,
        children: Vec<UiNode>,
    ) -> UiNode {
        UiNode {
            control_type_id,
            control_type_name: control_type_label(control_type_id).to_string(),
            automation_id: aid.to_string(),
            name: name.to_string(),
            class_name: class_name.to_string(),
            is_enabled: true,
            is_offscreen: false,
            patterns,
            children,
        }
    }

    #[derive(Clone, Copy)]
    enum NamingMode {
        AutomationIds,
        AutomationIdsWithoutNames,
        AutomationIdsWithOtherLanguage,
        KoreanFallbackOnly,
        EnglishFallbackOnly,
    }

    impl NamingMode {
        /// Returns the `(AutomationId, Name)` a node exposes in this mode.
        fn label(
            self,
            aid: &'static str,
            ko: &'static str,
            en: &'static str,
        ) -> (&'static str, &'static str) {
            match self {
                Self::AutomationIds => (aid, ko),
                Self::AutomationIdsWithoutNames => (aid, ""),
                Self::AutomationIdsWithOtherLanguage => (aid, "Andere Sprache"),
                Self::KoreanFallbackOnly => ("", ko),
                Self::EnglishFallbackOnly => ("", en),
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum MenuLayout {
        /// `PreferencesButton` -> `MicrophoneMenuFlyoutItem`.
        Win25H2,
        /// `AudioSourceMenuFlyoutSubItem` -> `SystemAudioMenuFlyoutItem` + `MicrophoneMenuFlyoutItem`,
        /// next to a `PreferencesButton` without a microphone item.
        Win26H2,
        /// `Win26H2` before `AudioSourceMenuFlyoutSubItem` has been added to the open flyout.
        Win26H2Partial,
        /// `PreferencesMenuFlyoutSubItem` -> `LegacyMicrophoneMenuFlyoutItem`.
        Legacy,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Submenu {
        AudioSource,
        Preferences,
    }

    #[derive(Clone, Copy)]
    enum ToggleItem {
        SystemAudio,
        Microphone,
    }

    impl MenuLayout {
        fn submenus(self) -> &'static [Submenu] {
            match self {
                Self::Win26H2 => &[Submenu::AudioSource, Submenu::Preferences],
                Self::Win25H2 | Self::Win26H2Partial | Self::Legacy => &[Submenu::Preferences],
            }
        }

        fn toggle_items(self, expanded: Submenu) -> &'static [ToggleItem] {
            match (self, expanded) {
                (Self::Win26H2, Submenu::AudioSource) => {
                    &[ToggleItem::SystemAudio, ToggleItem::Microphone]
                }
                (Self::Win25H2 | Self::Legacy, Submenu::Preferences) => &[ToggleItem::Microphone],
                _ => &[],
            }
        }
    }

    struct FakeMicControlBackend {
        naming: NamingMode,
        layout: MenuLayout,
        /// Layouts that successive `wait_until` polls switch to; empty means a single poll.
        scripted_layouts: VecDeque<MenuLayout>,
        hidden: bool,
        stage: usize,      // 0=closed, 1=settings open, 2=submenu open
        expanded: Submenu, // meaningful at stage 2
        mic_on: bool,
        system_audio_on: bool,
        auto_close_on_toggle: bool,
        fail_prefs_missing: bool,
        fail_toggle: bool,
        trace: Vec<String>,
        toggle_calls: usize,
    }

    impl FakeMicControlBackend {
        fn new(naming: NamingMode, hidden: bool, mic_on: bool) -> Self {
            Self {
                naming,
                layout: MenuLayout::Win25H2,
                scripted_layouts: VecDeque::new(),
                hidden,
                stage: 0,
                expanded: Submenu::Preferences,
                mic_on,
                system_audio_on: true,
                auto_close_on_toggle: true,
                fail_prefs_missing: false,
                fail_toggle: false,
                trace: Vec::new(),
                toggle_calls: 0,
            }
        }

        fn submenu_node(&self, submenu: Submenu) -> UiNode {
            let (aid, name) = match (submenu, self.layout) {
                (Submenu::AudioSource, _) => self.naming.label(
                    "AudioSourceMenuFlyoutSubItem",
                    "오디오 원본",
                    "Audio source",
                ),
                (Submenu::Preferences, MenuLayout::Legacy) => {
                    self.naming
                        .label("PreferencesMenuFlyoutSubItem", "기본 설정", "Preferences")
                }
                (Submenu::Preferences, _) => {
                    self.naming
                        .label("PreferencesButton", "기본 설정", "Preferences")
                }
            };
            node(
                50011,
                aid,
                name,
                "MenuFlyoutSubItem",
                NodePatterns {
                    expand_collapse: Some(if self.stage >= 2 && self.expanded == submenu {
                        ExpandKind::Expanded
                    } else {
                        ExpandKind::Collapsed
                    }),
                    ..Default::default()
                },
                vec![],
            )
        }

        fn toggle_node(&self, item: ToggleItem) -> UiNode {
            let ((aid, name), on) = match item {
                ToggleItem::SystemAudio => (
                    self.naming.label(
                        "SystemAudioMenuFlyoutItem",
                        "시스템 오디오 포함",
                        "Include system audio",
                    ),
                    self.system_audio_on,
                ),
                ToggleItem::Microphone => (
                    self.naming.label(
                        if self.layout == MenuLayout::Legacy {
                            "LegacyMicrophoneMenuFlyoutItem"
                        } else {
                            "MicrophoneMenuFlyoutItem"
                        },
                        "마이크 오디오 포함",
                        "Include microphone audio",
                    ),
                    self.mic_on,
                ),
            };
            node(
                50011,
                aid,
                name,
                "ToggleMenuFlyoutItem",
                NodePatterns {
                    toggle: Some(if on { ToggleKind::On } else { ToggleKind::Off }),
                    ..Default::default()
                },
                vec![],
            )
        }

        fn build_snapshot(&self) -> WindowTreeSnapshot {
            let (set_aid, set_name) = self.naming.label("SettingsButton", "설정", "Settings");

            let main_window = node(
                50032,
                "",
                "라이브 캡션",
                "LiveCaptionsDesktopWindow",
                NodePatterns::default(),
                vec![
                    node(
                        50033,
                        "CaptionsScrollViewer",
                        "SettingsButton PreferencesButton MicrophoneMenuFlyoutItem",
                        "ScrollViewer",
                        NodePatterns::default(),
                        vec![node(
                            50020,
                            "CaptionsTextBlock",
                            "PRIVATE TEXT",
                            "TextBlock",
                            NodePatterns::default(),
                            vec![],
                        )],
                    ),
                    node(
                        50000,
                        set_aid,
                        set_name,
                        "Button",
                        NodePatterns {
                            invoke: true,
                            ..Default::default()
                        },
                        vec![],
                    ),
                ],
            );

            let mut popups = Vec::new();
            if self.stage >= 1 && !self.fail_prefs_missing {
                popups.push(node(
                    50033,
                    "",
                    "팝업 호스트",
                    "Xaml_WindowedPopupClass",
                    NodePatterns::default(),
                    vec![node(
                        50009,
                        "SettingsMenuFlyout",
                        "",
                        "MenuFlyout",
                        NodePatterns::default(),
                        self.layout
                            .submenus()
                            .iter()
                            .map(|&submenu| self.submenu_node(submenu))
                            .collect(),
                    )],
                ));
            }
            if self.stage >= 2 {
                popups.push(node(
                    50033,
                    "",
                    "팝업 호스트",
                    "Xaml_WindowedPopupClass",
                    NodePatterns::default(),
                    vec![node(
                        50009,
                        "SettingsMenuFlyout",
                        "",
                        "MenuFlyout",
                        NodePatterns::default(),
                        self.layout
                            .toggle_items(self.expanded)
                            .iter()
                            .map(|&item| self.toggle_node(item))
                            .collect(),
                    )],
                ));
            }

            WindowTreeSnapshot {
                main_window,
                popups,
            }
        }
    }

    impl MicControlBackend for FakeMicControlBackend {
        fn is_window_hidden(&self) -> bool {
            self.hidden
        }

        fn reveal_for_menu(&mut self, strategy: HideStrategy) -> Result<(), String> {
            self.trace.push(format!("reveal:{strategy}"));
            self.hidden = false;
            Ok(())
        }

        fn rehide_after_menu(&mut self, strategy: HideStrategy) {
            self.trace.push(format!("rehide:{strategy}"));
            self.hidden = true;
        }

        fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String> {
            Ok(self.build_snapshot())
        }

        fn activate(&mut self, locator: &NodeLocator) -> Result<(), String> {
            match locator.activation {
                ActivationKind::Invoke => {
                    self.trace.push("invoke".to_string());
                    if self.stage < 1 {
                        self.stage = 1;
                    }
                }
                ActivationKind::Expand => {
                    self.trace.push("expand".to_string());
                    self.expanded = self.layout.submenus()[*locator.child_indices.last().unwrap()];
                    if self.stage < 2 {
                        self.stage = 2;
                    }
                }
            }
            Ok(())
        }

        fn toggle(&mut self, locator: &NodeLocator) -> Result<(), String> {
            self.trace.push("toggle".to_string());
            self.toggle_calls += 1;
            if self.fail_toggle {
                return Err("synthetic toggle error".to_string());
            }
            let items = self.layout.toggle_items(self.expanded);
            match items[*locator.child_indices.last().unwrap()] {
                ToggleItem::SystemAudio => self.system_audio_on = !self.system_audio_on,
                ToggleItem::Microphone => self.mic_on = !self.mic_on,
            }
            if self.auto_close_on_toggle {
                self.stage = 0;
            }
            Ok(())
        }

        fn wait_until(
            &mut self,
            _timeout: Duration,
            predicate: &mut dyn FnMut(&WindowTreeSnapshot) -> bool,
        ) -> Result<WindowTreeSnapshot, String> {
            loop {
                if let Some(layout) = self.scripted_layouts.pop_front() {
                    self.layout = layout;
                }
                let snap = self.build_snapshot();
                if predicate(&snap) || self.scripted_layouts.is_empty() {
                    return Ok(snap);
                }
            }
        }

        fn close_menus(&mut self, depth: usize) {
            self.trace.push(format!("close:{depth}"));
            self.stage = 0;
        }
    }

    #[test]
    fn get_and_set_work_via_automation_id_korean_and_english_fallbacks() {
        for mode in [
            NamingMode::AutomationIds,
            NamingMode::KoreanFallbackOnly,
            NamingMode::EnglishFallbackOnly,
        ] {
            let mut backend = FakeMicControlBackend::new(mode, false, false);
            let got = run_mic_get(
                &mut backend,
                HideStrategy::Restore,
                Duration::from_millis(50),
            )
            .expect("get succeeds");
            assert!(!got.enabled);
            assert_eq!(backend.stage, 0, "menus must be closed after get");

            // Turning on from off toggles once and verifies via reopen when flyout auto-closes.
            let set_on = run_mic_set(
                &mut backend,
                true,
                HideStrategy::Restore,
                Duration::from_millis(50),
            )
            .expect("set on succeeds");
            assert!(!set_on.before);
            assert!(set_on.after);
            assert!(set_on.toggled);
            assert_eq!(backend.toggle_calls, 1);
            assert_eq!(backend.stage, 0);

            // Setting on again when already on MUST NOT toggle.
            let set_same = run_mic_set(
                &mut backend,
                true,
                HideStrategy::Restore,
                Duration::from_millis(50),
            )
            .expect("idempotent set on succeeds");
            assert!(set_same.before);
            assert!(set_same.after);
            assert!(!set_same.toggled);
            assert_eq!(backend.toggle_calls, 1);
        }
    }

    #[test]
    fn set_closes_menus_and_rehides_for_both_hide_strategies_even_on_error() {
        for strategy in [HideStrategy::Restore, HideStrategy::Offscreen] {
            // Normal hidden flow: reveal -> menu ops -> close -> rehide.
            let mut ok_backend = FakeMicControlBackend::new(NamingMode::AutomationIds, true, false);
            ok_backend.auto_close_on_toggle = false;
            let res = run_mic_set(&mut ok_backend, true, strategy, Duration::from_millis(50))
                .expect("hidden set succeeds");
            assert!(res.after);
            assert!(ok_backend.hidden, "window must be re-hidden after set");
            assert_eq!(
                ok_backend.trace,
                vec![
                    format!("reveal:{strategy}"),
                    "invoke".to_string(),
                    "expand".to_string(),
                    "toggle".to_string(),
                    "close:2".to_string(),
                    format!("rehide:{strategy}"),
                ]
            );

            // Missing PreferencesButton error: still closes opened Settings menu and re-hides.
            let mut err_backend =
                FakeMicControlBackend::new(NamingMode::AutomationIds, true, false);
            err_backend.fail_prefs_missing = true;
            let err = run_mic_get(&mut err_backend, strategy, Duration::from_millis(50))
                .expect_err("missing preferences fails");
            assert!(err.contains("PreferencesButton"));
            assert!(err_backend.hidden, "window must be re-hidden on error");
            assert_eq!(
                err_backend.trace,
                vec![
                    format!("reveal:{strategy}"),
                    "invoke".to_string(),
                    "close:1".to_string(),
                    format!("rehide:{strategy}"),
                ]
            );

            // Toggle error: still closes both menus and re-hides.
            let mut tog_err = FakeMicControlBackend::new(NamingMode::AutomationIds, true, false);
            tog_err.fail_toggle = true;
            let err = run_mic_set(&mut tog_err, true, strategy, Duration::from_millis(50))
                .expect_err("toggle failure surfaces error");
            assert!(err.contains("synthetic toggle error"));
            assert!(tog_err.hidden);
            assert_eq!(
                tog_err.trace,
                vec![
                    format!("reveal:{strategy}"),
                    "invoke".to_string(),
                    "expand".to_string(),
                    "toggle".to_string(),
                    "close:2".to_string(),
                    format!("rehide:{strategy}"),
                ]
            );
        }
    }

    #[test]
    fn win26h2_audio_source_submenu_gets_and_sets_mic_without_touching_system_audio() {
        for mode in [
            NamingMode::AutomationIdsWithoutNames,
            NamingMode::KoreanFallbackOnly,
            NamingMode::EnglishFallbackOnly,
        ] {
            let mut backend = FakeMicControlBackend::new(mode, false, false);
            backend.layout = MenuLayout::Win26H2;
            let timeout = Duration::from_millis(50);

            let got = run_mic_get(&mut backend, HideStrategy::Restore, timeout).expect("get");
            assert!(!got.enabled);
            assert_eq!(backend.trace, ["invoke", "expand", "close:2"]);

            // The flyout auto-closes on toggle, so set reopens it once to verify.
            backend.trace.clear();
            let set_on = run_mic_set(&mut backend, true, HideStrategy::Restore, timeout)
                .expect("set on succeeds");
            assert!(!set_on.before && set_on.after && set_on.toggled);
            assert_eq!(backend.toggle_calls, 1);
            assert_eq!(
                backend.trace,
                ["invoke", "expand", "toggle", "invoke", "expand", "close:2"]
            );
            assert_eq!(backend.expanded, Submenu::AudioSource);
            assert!(backend.mic_on);
            assert!(backend.system_audio_on);
        }
    }

    #[test]
    fn legacy_mic_item_under_preferences_sub_item_works_in_other_languages() {
        let mut backend =
            FakeMicControlBackend::new(NamingMode::AutomationIdsWithOtherLanguage, false, false);
        backend.layout = MenuLayout::Legacy;
        let timeout = Duration::from_millis(50);

        let set_on = run_mic_set(&mut backend, true, HideStrategy::Restore, timeout)
            .expect("set on succeeds");
        assert!(set_on.after && set_on.toggled);
        let got = run_mic_get(&mut backend, HideStrategy::Restore, timeout).expect("get");
        assert!(got.enabled);
    }

    #[test]
    fn audio_source_appearing_after_preferences_is_still_selected() {
        // (stage before the call, layouts seen by the polls that follow)
        let after_invoke = (0, vec![MenuLayout::Win26H2Partial, MenuLayout::Win26H2]);
        let already_open = (1, vec![MenuLayout::Win26H2]);
        for (stage, polls) in [after_invoke, already_open] {
            let mut backend = FakeMicControlBackend::new(NamingMode::AutomationIds, false, false);
            backend.layout = MenuLayout::Win26H2Partial;
            backend.stage = stage;
            backend.scripted_layouts = polls.into();

            let set_on = run_mic_set(
                &mut backend,
                true,
                HideStrategy::Restore,
                Duration::from_millis(1500),
            )
            .expect("set on succeeds");
            assert!(set_on.after && set_on.toggled);
            assert_eq!(backend.expanded, Submenu::AudioSource);
        }
    }
}
