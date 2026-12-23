//! UI Automation menu driver for Live Captions' "Include microphone audio" toggle (CAP-1).
//!
//! Navigation path on Windows 11 26H2: `SettingsButton` (Invoke) ->
//! `AudioSourceMenuFlyoutSubItem` (Expand) -> `MicrophoneMenuFlyoutItem` (Toggle).
//! Menus without that submenu (25H2, P-1 dump) keep the item under `PreferencesButton`.
//!
//! - Matches `AutomationId` first, falling back to Korean and English `Name`s.
//! - Skips `CaptionsScrollViewer` and caption text subtrees completely (never reads or logs caption text).
//! - Temporarily reveals a hidden/minimized window without stealing focus (`SW_SHOWNOACTIVATE`,
//!   never `SetForegroundWindow`), closes opened menus, and restores RTT's hidden state even on error.

use std::mem::size_of;
use std::thread;
use std::time::{Duration, Instant};

use log::debug;
use windows::core::{Interface, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, RPC_E_CHANGED_MODE, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    ExpandCollapseState_PartiallyExpanded, IUIAutomation, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
    IUIAutomationTreeWalker, ToggleState_Off, ToggleState_On, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsTogglePatternAvailablePropertyId, UIA_TogglePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetSystemMetrics, GetWindowLongW, GetWindowPlacement, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostMessageW, SetWindowLongW, SetWindowPlacement, ShowWindow,
    GWL_EXSTYLE, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
    WINDOWPLACEMENT, WM_KEYDOWN, WM_KEYUP, WPF_SETMINPOSITION, WS_EX_TOOLWINDOW,
};

use crate::controller::ControllerError;
use crate::uia::is_hwnd_alive;

const VK_ESCAPE: usize = 0x1B;
const MAX_TREE_DEPTH: usize = 16;
const MENU_WAIT_TIMEOUT: Duration = Duration::from_millis(1_500);
const POST_TOGGLE_WAIT_TIMEOUT: Duration = Duration::from_millis(400);
const POLL_SLICE: Duration = Duration::from_millis(10);
const REVEAL_SETTLE_TIMEOUT: Duration = Duration::from_millis(300);
const REVEAL_POST_DELAY: Duration = Duration::from_millis(100);
/// How long `Preferences` may be the only submenu before the menu counts as having no `AudioSource`.
const SUBMENU_PREFS_SETTLE: Duration = Duration::from_millis(80);

const REDACTED_SUBTREE_IDS: &[&str] = &["CaptionsScrollViewer"];
const REDACTED_NODE_IDS: &[&str] = &["CaptionsTextBlock", "ReadyToCaptionTextBlock"];

const SETTINGS_AID: &str = "SettingsButton";
const SETTINGS_NAMES: &[&str] = &["설정", "Settings"]; // hangul-ok: B-4 Windows Live Captions UIA label

const AUDIO_SOURCE_NAMES: &[&str] = &["오디오 원본", "Audio source"]; // hangul-ok: B-4 Windows Live Captions UIA label

const PREFERENCES_AID: &str = "PreferencesButton";
const PREFERENCES_NAMES: &[&str] = &["기본 설정", "Preferences"]; // hangul-ok: B-4 Windows Live Captions UIA label

const MICROPHONE_AID: &str = "MicrophoneMenuFlyoutItem";
const MICROPHONE_NAMES: &[&str] = &["마이크 오디오 포함", "Include microphone audio"]; // hangul-ok: B-4 Windows Live Captions UIA label

const MICROPHONE_ERROR_TIP_AID: &str = "MicrophoneErrorTip";

/// Temporary reveal strategy when the Live Captions window is hidden/minimized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RevealStrategy {
    /// Alternative dropped from the default in P-1 measurement; constructed in tests only.
    #[cfg_attr(not(test), allow(dead_code))]
    Restore,
    #[default]
    Offscreen,
}

/// Default hidden-window reveal strategy selected by P-1 empirical measurement.
pub(crate) const DEFAULT_REVEAL_STRATEGY: RevealStrategy = RevealStrategy::Offscreen;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleVal {
    Off,
    On,
    Indeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpandVal {
    Collapsed,
    Expanded,
    PartiallyExpanded,
    LeafNode,
}

#[derive(Debug, Clone, Default)]
struct MenuNode {
    automation_id: String,
    name: String,
    is_offscreen: bool,
    has_invoke: bool,
    expand: Option<ExpandVal>,
    toggle: Option<ToggleVal>,
    children: Vec<MenuNode>,
}

#[derive(Debug, Clone, Default)]
struct MenuSnapshot {
    main: MenuNode,
    popups: Vec<MenuNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchTier {
    ExactAutomationId = 0,
    ExactName = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    Invoke,
    Expand,
    Toggle,
}

#[derive(Debug, Clone)]
struct Locator {
    popup_index: Option<usize>,
    child_indices: Vec<usize>,
    tier: MatchTier,
    action: ActionKind,
}

struct TargetSpec<'a> {
    aids: &'a [&'a str],
    names: &'a [&'a str],
    action: ActionKind,
}

const SETTINGS_SPEC: TargetSpec<'static> = TargetSpec {
    aids: &[SETTINGS_AID],
    names: SETTINGS_NAMES,
    action: ActionKind::Invoke,
};

const AUDIO_SOURCE_SPEC: TargetSpec<'static> = TargetSpec {
    aids: &["AudioSourceMenuFlyoutSubItem"],
    names: AUDIO_SOURCE_NAMES,
    action: ActionKind::Expand,
};

const PREFERENCES_SPEC: TargetSpec<'static> = TargetSpec {
    aids: &[PREFERENCES_AID, "PreferencesMenuFlyoutSubItem"],
    names: PREFERENCES_NAMES,
    action: ActionKind::Expand,
};

const MICROPHONE_SPEC: TargetSpec<'static> = TargetSpec {
    aids: &[MICROPHONE_AID, "LegacyMicrophoneMenuFlyoutItem"],
    names: MICROPHONE_NAMES,
    action: ActionKind::Toggle,
};

trait MenuBackend {
    fn is_hidden(&self) -> bool;
    fn reveal(&mut self, strategy: RevealStrategy) -> Result<(), ControllerError>;
    fn rehide(&mut self, strategy: RevealStrategy);
    fn snapshot(&mut self) -> Result<MenuSnapshot, ControllerError>;
    fn activate(&mut self, locator: &Locator) -> Result<(), ControllerError>;
    fn toggle(&mut self, locator: &Locator) -> Result<(), ControllerError>;
    fn wait_until(
        &mut self,
        timeout: Duration,
        pred: &mut dyn FnMut(&MenuSnapshot) -> bool,
    ) -> Result<MenuSnapshot, ControllerError>;
    fn close_menus(&mut self, depth: usize);
}

fn is_redacted_subtree(aid: &str) -> bool {
    REDACTED_SUBTREE_IDS
        .iter()
        .any(|&id| id.eq_ignore_ascii_case(aid))
}

fn is_redacted_node(aid: &str) -> bool {
    REDACTED_NODE_IDS
        .iter()
        .any(|&id| id.eq_ignore_ascii_case(aid))
}

fn find_target(snapshot: &MenuSnapshot, spec: &TargetSpec<'_>) -> Option<Locator> {
    let mut best: Option<Locator> = None;
    for (idx, popup) in snapshot.popups.iter().enumerate() {
        let mut path = Vec::new();
        search_rec(popup, Some(idx), spec, &mut path, &mut best);
    }
    let mut main_path = Vec::new();
    search_rec(&snapshot.main, None, spec, &mut main_path, &mut best);
    best
}

fn search_rec(
    node: &MenuNode,
    popup_index: Option<usize>,
    spec: &TargetSpec<'_>,
    path: &mut Vec<usize>,
    best: &mut Option<Locator>,
) {
    if is_redacted_subtree(&node.automation_id) {
        return;
    }

    if let Some(tier) = match_node(node, spec) {
        if supports_action(node, spec.action) {
            let is_better = best.as_ref().is_none_or(|cur| tier < cur.tier);
            if is_better {
                *best = Some(Locator {
                    popup_index,
                    child_indices: path.clone(),
                    tier,
                    action: spec.action,
                });
            }
        }
    }

    for (idx, child) in node.children.iter().enumerate() {
        path.push(idx);
        search_rec(child, popup_index, spec, path, best);
        path.pop();
    }
}

fn match_node(node: &MenuNode, spec: &TargetSpec<'_>) -> Option<MatchTier> {
    if is_redacted_node(&node.automation_id) {
        return None;
    }
    if !node.automation_id.is_empty() && spec.aids.contains(&node.automation_id.as_str()) {
        return Some(MatchTier::ExactAutomationId);
    }
    let trimmed = node.name.trim();
    if !trimmed.is_empty() {
        for &candidate in spec.names {
            if trimmed == candidate || trimmed.eq_ignore_ascii_case(candidate) {
                return Some(MatchTier::ExactName);
            }
        }
    }
    None
}

fn supports_action(node: &MenuNode, action: ActionKind) -> bool {
    match action {
        ActionKind::Invoke => node.has_invoke,
        ActionKind::Expand => node.expand.is_some_and(|e| e != ExpandVal::LeafNode),
        ActionKind::Toggle => node.toggle.is_some(),
    }
}

fn resolve_node<'a>(snapshot: &'a MenuSnapshot, loc: &Locator) -> Option<&'a MenuNode> {
    let mut cur = match loc.popup_index {
        None => &snapshot.main,
        Some(idx) => snapshot.popups.get(idx)?,
    };
    for &idx in &loc.child_indices {
        cur = cur.children.get(idx)?;
    }
    Some(cur)
}

fn read_toggle(snapshot: &MenuSnapshot, loc: &Locator) -> Result<bool, ControllerError> {
    let node = resolve_node(snapshot, loc).ok_or_else(|| {
        ControllerError::Win32("MicrophoneMenuFlyoutItem locator no longer resolves".to_string())
    })?;
    match node.toggle {
        Some(ToggleVal::On) => Ok(true),
        Some(ToggleVal::Off) => Ok(false),
        Some(ToggleVal::Indeterminate) => Err(ControllerError::Win32(
            "MicrophoneMenuFlyoutItem ToggleState is Indeterminate".to_string(),
        )),
        None => Err(ControllerError::Win32(
            "MicrophoneMenuFlyoutItem has no TogglePattern".to_string(),
        )),
    }
}

fn is_mic_error_tip_visible(snapshot: &MenuSnapshot) -> bool {
    fn check(node: &MenuNode) -> bool {
        if is_redacted_subtree(&node.automation_id) {
            return false;
        }
        if node.automation_id == MICROPHONE_ERROR_TIP_AID && !node.is_offscreen {
            return true;
        }
        node.children.iter().any(check)
    }

    check(&snapshot.main) || snapshot.popups.iter().any(check)
}

/// Submenu that holds the mic item, with its representative id for error messages.
fn find_mic_submenu(snapshot: &MenuSnapshot) -> Option<(&'static str, Locator)> {
    [&AUDIO_SOURCE_SPEC, &PREFERENCES_SPEC]
        .into_iter()
        .find_map(|spec| find_target(snapshot, spec).map(|loc| (spec.aids[0], loc)))
}

fn open_mic_item(
    backend: &mut dyn MenuBackend,
    wait_timeout: Duration,
) -> Result<(MenuSnapshot, Locator, usize), (ControllerError, usize)> {
    let mut depth = 0usize;
    let mut snap = backend.snapshot().map_err(|e| (e, depth))?;

    if let Some(loc) = find_target(&snap, &MICROPHONE_SPEC) {
        return Ok((snap, loc, depth));
    }

    if find_target(&snap, &AUDIO_SOURCE_SPEC).is_none() {
        if find_target(&snap, &PREFERENCES_SPEC).is_none() {
            let settings_loc = find_target(&snap, &SETTINGS_SPEC).ok_or_else(|| {
                (
                    ControllerError::Win32("SettingsButton not found in Live Captions".to_string()),
                    depth,
                )
            })?;
            backend.activate(&settings_loc).map_err(|e| (e, depth))?;
            depth += 1;
        }

        // The flyout can fill in gradually, showing Preferences before AudioSource.
        let settle = wait_timeout.min(SUBMENU_PREFS_SETTLE);
        let mut first_seen: Option<Instant> = None;
        snap = backend
            .wait_until(wait_timeout, &mut |s| {
                find_target(s, &AUDIO_SOURCE_SPEC).is_some()
                    || find_target(s, &MICROPHONE_SPEC).is_some()
                    || (find_target(s, &PREFERENCES_SPEC).is_some()
                        && first_seen.get_or_insert_with(Instant::now).elapsed() >= settle)
            })
            .map_err(|e| (e, depth))?;

        if let Some(loc) = find_target(&snap, &MICROPHONE_SPEC) {
            return Ok((snap, loc, depth));
        }
    }

    let (submenu, submenu_loc) = find_mic_submenu(&snap).ok_or_else(|| {
        (
            ControllerError::Win32(
                "AudioSourceMenuFlyoutSubItem or PreferencesButton not found after invoking SettingsButton"
                    .to_string(),
            ),
            depth,
        )
    })?;
    backend.activate(&submenu_loc).map_err(|e| (e, depth))?;
    depth += 1;

    snap = backend
        .wait_until(wait_timeout, &mut |s| {
            find_target(s, &MICROPHONE_SPEC).is_some()
        })
        .map_err(|e| (e, depth))?;

    let mic_loc = find_target(&snap, &MICROPHONE_SPEC).ok_or_else(|| {
        (
            ControllerError::Win32(format!(
                "MicrophoneMenuFlyoutItem not found after expanding {submenu}"
            )),
            depth,
        )
    })?;

    Ok((snap, mic_loc, depth))
}

fn read_include_microphone_with_backend(
    backend: &mut dyn MenuBackend,
    strategy: RevealStrategy,
    wait_timeout: Duration,
) -> Result<bool, ControllerError> {
    let revealed = if backend.is_hidden() {
        backend.reveal(strategy)?;
        true
    } else {
        false
    };

    let result = match open_mic_item(backend, wait_timeout) {
        Ok((snap, loc, depth)) => {
            let val = read_toggle(&snap, &loc);
            let tip_visible = is_mic_error_tip_visible(&snap);
            if depth > 0 {
                backend.close_menus(depth);
            }
            if tip_visible {
                debug!("Live Captions MicrophoneErrorTip observed visible during mic read");
            }
            val
        }
        Err((err, depth)) => {
            if depth > 0 {
                backend.close_menus(depth);
            }
            Err(err)
        }
    };

    if revealed {
        backend.rehide(strategy);
    }
    result
}

fn set_include_microphone_with_backend(
    backend: &mut dyn MenuBackend,
    desired: bool,
    strategy: RevealStrategy,
    wait_timeout: Duration,
) -> Result<bool, ControllerError> {
    let revealed = if backend.is_hidden() {
        backend.reveal(strategy)?;
        true
    } else {
        false
    };

    let result = set_revealed(backend, desired, wait_timeout);

    if revealed {
        backend.rehide(strategy);
    }
    result
}

fn set_revealed(
    backend: &mut dyn MenuBackend,
    desired: bool,
    wait_timeout: Duration,
) -> Result<bool, ControllerError> {
    let (snap, loc, depth) = match open_mic_item(backend, wait_timeout) {
        Ok(v) => v,
        Err((err, d)) => {
            if d > 0 {
                backend.close_menus(d);
            }
            return Err(err);
        }
    };

    let before = match read_toggle(&snap, &loc) {
        Ok(v) => v,
        Err(err) => {
            if depth > 0 {
                backend.close_menus(depth);
            }
            return Err(err);
        }
    };

    if before == desired {
        if depth > 0 {
            backend.close_menus(depth);
        }
        return Ok(before);
    }

    if let Err(err) = backend.toggle(&loc) {
        if depth > 0 {
            backend.close_menus(depth);
        }
        return Err(err);
    }

    let post_snap = match backend.wait_until(wait_timeout.min(POST_TOGGLE_WAIT_TIMEOUT), &mut |s| {
        match find_target(s, &MICROPHONE_SPEC) {
            Some(l) => read_toggle(s, &l).is_ok_and(|v| v == desired),
            None => true,
        }
    }) {
        Ok(s) => s,
        Err(err) => {
            if depth > 0 {
                backend.close_menus(depth);
            }
            return Err(err);
        }
    };

    let tip_visible = is_mic_error_tip_visible(&post_snap);
    if let Some(after_loc) = find_target(&post_snap, &MICROPHONE_SPEC) {
        let after = match read_toggle(&post_snap, &after_loc) {
            Ok(v) => v,
            Err(err) => {
                if depth > 0 {
                    backend.close_menus(depth);
                }
                return Err(err);
            }
        };
        if depth > 0 {
            backend.close_menus(depth);
        }
        if tip_visible {
            debug!("Live Captions MicrophoneErrorTip observed visible after mic toggle");
        }
        if after != desired {
            return Err(ControllerError::Win32(format!(
                "Live Captions microphone toggle verification mismatch: expected {desired}, got {after}"
            )));
        }
    } else {
        // LF-H2: Flyout auto-closed on toggle; do not reopen the menu just to verify.
        if !post_snap.popups.is_empty() && depth > 0 {
            backend.close_menus(depth);
        }
        if tip_visible {
            debug!("Live Captions MicrophoneErrorTip observed visible after mic toggle");
        }
    }

    Ok(before)
}

/// Public crate-internal entry point for [`crate::LiveCaptionsController::include_microphone`].
pub(crate) fn win32_include_microphone(
    hwnd: HWND,
    hid_window: bool,
) -> Result<bool, ControllerError> {
    let mut backend = Win32MenuBackend::attach(hwnd, hid_window)?;
    read_include_microphone_with_backend(&mut backend, DEFAULT_REVEAL_STRATEGY, MENU_WAIT_TIMEOUT)
}

/// Public crate-internal entry point for
/// [`crate::LiveCaptionsController::set_include_microphone_returning_prev`].
pub(crate) fn win32_set_include_microphone_returning_prev(
    hwnd: HWND,
    hid_window: bool,
    on: bool,
) -> Result<bool, ControllerError> {
    let mut backend = Win32MenuBackend::attach(hwnd, hid_window)?;
    set_include_microphone_with_backend(
        &mut backend,
        on,
        DEFAULT_REVEAL_STRATEGY,
        MENU_WAIT_TIMEOUT,
    )
}

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init_mta() -> Result<Self, ControllerError> {
        // SAFETY: Initializes COM MTA on this thread; `S_OK`/`S_FALSE` must pair with
        // `CoUninitialize`, whereas `RPC_E_CHANGED_MODE` indicates COM is already initialized
        // in another apartment and must not be uninitialized by us.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(ControllerError::Win32(format!(
                "CoInitializeEx failed: {hr:?}"
            )))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Paired 1:1 with successful `CoInitializeEx` on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct SavedReveal {
    ex_style: i32,
    placement: Option<WINDOWPLACEMENT>,
}

struct CapturedNode {
    element: IUIAutomationElement,
    children: Vec<CapturedNode>,
}

struct Win32MenuBackend {
    _com: ComGuard,
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    hwnd: HWND,
    pid: u32,
    hid_window: bool,
    saved_reveal: Option<SavedReveal>,
    last_main: Option<CapturedNode>,
    last_popups: Vec<CapturedNode>,
    expanded: Vec<IUIAutomationElement>,
}

impl Win32MenuBackend {
    fn attach(hwnd: HWND, hid_window: bool) -> Result<Self, ControllerError> {
        if !is_hwnd_alive(hwnd) {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }
        let pid = window_pid(hwnd);
        if pid == 0 {
            return Err(ControllerError::Win32(
                "failed to query ProcessId of LiveCaptionsDesktopWindow".to_string(),
            ));
        }
        let com = ComGuard::init_mta()?;
        // SAFETY: COM is active on this thread; `CUIAutomation` is a standard Windows class.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(
                |e| ControllerError::Win32(format!("CoCreateInstance(CUIAutomation): {e}")),
            )?;
        // SAFETY: `automation` is a valid `IUIAutomation` COM pointer.
        let walker = unsafe { automation.RawViewWalker() }
            .map_err(|e| ControllerError::Win32(format!("RawViewWalker: {e}")))?;

        Ok(Self {
            _com: com,
            automation,
            walker,
            hwnd,
            pid,
            hid_window,
            saved_reveal: None,
            last_main: None,
            last_popups: Vec::new(),
            expanded: Vec::new(),
        })
    }

    fn resolve_live(&self, loc: &Locator) -> Result<IUIAutomationElement, ControllerError> {
        let mut cur = match loc.popup_index {
            None => self.last_main.as_ref().ok_or_else(|| {
                ControllerError::Win32("no Live Captions main tree snapshot available".to_string())
            })?,
            Some(idx) => self
                .last_popups
                .get(idx)
                .ok_or_else(|| ControllerError::Win32(format!("popup index {idx} out of range")))?,
        };
        for &idx in &loc.child_indices {
            cur = cur
                .children
                .get(idx)
                .ok_or_else(|| ControllerError::Win32(format!("child index {idx} out of range")))?;
        }
        Ok(cur.element.clone())
    }
}

impl MenuBackend for Win32MenuBackend {
    fn is_hidden(&self) -> bool {
        if !is_hwnd_alive(self.hwnd) {
            return false;
        }
        // SAFETY: `IsIconic` safely inspects minimized state on a live HWND.
        self.hid_window || unsafe { IsIconic(self.hwnd).as_bool() }
    }

    fn reveal(&mut self, strategy: RevealStrategy) -> Result<(), ControllerError> {
        if !is_hwnd_alive(self.hwnd) {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }
        // SAFETY: `self.hwnd` was verified alive above.
        let ex_style = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) };
        let placement = get_window_placement(self.hwnd);
        self.saved_reveal = Some(SavedReveal {
            ex_style,
            placement,
        });

        match strategy {
            RevealStrategy::Restore => {
                // SAFETY: Non-activating restore (`SW_SHOWNOACTIVATE`) preserves foreground focus.
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
            RevealStrategy::Offscreen => {
                if let Some(mut wp) = placement {
                    let w = (wp.rcNormalPosition.right - wp.rcNormalPosition.left).max(400);
                    let h = (wp.rcNormalPosition.bottom - wp.rcNormalPosition.top).max(160);
                    // SAFETY: `GetSystemMetrics` safely queries virtual desktop origin.
                    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
                    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
                    let off_x = vx.saturating_sub(w).saturating_sub(500);
                    let off_y = vy.saturating_sub(h).saturating_sub(500);
                    wp.rcNormalPosition = RECT {
                        left: off_x,
                        top: off_y,
                        right: off_x + w,
                        bottom: off_y + h,
                    };
                    wp.showCmd = SW_SHOWNOACTIVATE.0 as u32;
                    // SAFETY: Atomic non-activating offscreen placement avoids on-screen flash.
                    unsafe {
                        let _ = SetWindowPlacement(self.hwnd, &wp);
                    }
                } else {
                    // SAFETY: Fallback non-activating restore when placement is unavailable.
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            }
        }

        let deadline = Instant::now() + REVEAL_SETTLE_TIMEOUT;
        while Instant::now() < deadline {
            // SAFETY: `IsIconic` safely inspects minimized state.
            if !unsafe { IsIconic(self.hwnd).as_bool() } {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        thread::sleep(REVEAL_POST_DELAY);
        Ok(())
    }

    fn rehide(&mut self, strategy: RevealStrategy) {
        let Some(saved) = self.saved_reveal.take() else {
            return;
        };
        if !is_hwnd_alive(self.hwnd) {
            return;
        }
        let target_ex_style = if self.hid_window {
            saved.ex_style | WS_EX_TOOLWINDOW.0 as i32
        } else {
            saved.ex_style
        };
        // SAFETY: Re-applies minimized + tool-window hidden state without stealing focus or ever
        // removing WS_EX_TOOLWINDOW. Applies two-step placement (minimize in place while still
        // off-screen, then restore saved rcNormalPosition while already minimized) so Windows
        // never moves the restored window onto the visible desktop before minimizing it.
        unsafe {
            if let Some(saved_wp) = saved.placement {
                let current_wp = get_window_placement(self.hwnd);
                for wp in rehide_steps(current_wp, saved_wp, strategy) {
                    let _ = SetWindowPlacement(self.hwnd, &wp);
                }
            } else {
                let _ = ShowWindow(self.hwnd, SW_SHOWMINNOACTIVE);
            }
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, target_ex_style);
        }
    }

    fn snapshot(&mut self) -> Result<MenuSnapshot, ControllerError> {
        if !is_hwnd_alive(self.hwnd) {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }
        // SAFETY: `self.automation` is valid and `self.hwnd` was verified alive.
        let main_elem = unsafe { self.automation.ElementFromHandle(self.hwnd) }
            .map_err(|e| ControllerError::Win32(format!("ElementFromHandle(main): {e}")))?;
        let (main, main_cap) = walk_element(&self.walker, main_elem, 0, false);

        let popup_hwnds = find_same_pid_popups(self.pid, self.hwnd);
        for &phwnd in &popup_hwnds {
            if phwnd != self.hwnd {
                crate::controller::apply_stealth_to_hwnd(phwnd);
            }
        }
        let mut popups = Vec::new();
        let mut popup_caps = Vec::new();
        for phwnd in popup_hwnds {
            // SAFETY: `self.automation` is valid and `phwnd` was enumerated as visible.
            if let Ok(elem) = unsafe { self.automation.ElementFromHandle(phwnd) } {
                let (node, cap) = walk_element(&self.walker, elem, 0, false);
                popups.push(node);
                popup_caps.push(cap);
            }
        }

        self.last_main = Some(main_cap);
        self.last_popups = popup_caps;
        Ok(MenuSnapshot { main, popups })
    }

    fn activate(&mut self, locator: &Locator) -> Result<(), ControllerError> {
        let elem = self.resolve_live(locator)?;
        match locator.action {
            ActionKind::Invoke => {
                // SAFETY: Valid COM UIA element advertising InvokePattern.
                let unk = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) }.map_err(|e| {
                    ControllerError::Win32(format!("GetCurrentPattern(Invoke): {e}"))
                })?;
                let pat: IUIAutomationInvokePattern = unk.cast().map_err(|e| {
                    ControllerError::Win32(format!("cast IUIAutomationInvokePattern: {e}"))
                })?;
                // SAFETY: Valid `IUIAutomationInvokePattern` COM interface.
                unsafe { pat.Invoke() }
                    .map_err(|e| ControllerError::Win32(format!("Invoke(): {e}")))?;
            }
            ActionKind::Expand => {
                // SAFETY: Valid COM UIA element advertising ExpandCollapsePattern.
                let unk = unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) }.map_err(
                    |e| ControllerError::Win32(format!("GetCurrentPattern(ExpandCollapse): {e}")),
                )?;
                let pat: IUIAutomationExpandCollapsePattern = unk.cast().map_err(|e| {
                    ControllerError::Win32(format!("cast IUIAutomationExpandCollapsePattern: {e}"))
                })?;
                // SAFETY: Valid `IUIAutomationExpandCollapsePattern` COM interface.
                unsafe { pat.Expand() }
                    .map_err(|e| ControllerError::Win32(format!("Expand(): {e}")))?;
                self.expanded.push(elem);
            }
            ActionKind::Toggle => {
                return self.toggle(locator);
            }
        }
        Ok(())
    }

    fn toggle(&mut self, locator: &Locator) -> Result<(), ControllerError> {
        let elem = self.resolve_live(locator)?;
        // SAFETY: Valid COM UIA element advertising TogglePattern.
        let unk = unsafe { elem.GetCurrentPattern(UIA_TogglePatternId) }
            .map_err(|e| ControllerError::Win32(format!("GetCurrentPattern(Toggle): {e}")))?;
        let pat: IUIAutomationTogglePattern = unk
            .cast()
            .map_err(|e| ControllerError::Win32(format!("cast IUIAutomationTogglePattern: {e}")))?;
        // SAFETY: Valid `IUIAutomationTogglePattern` COM interface.
        unsafe { pat.Toggle() }.map_err(|e| ControllerError::Win32(format!("Toggle(): {e}")))
    }

    fn wait_until(
        &mut self,
        timeout: Duration,
        pred: &mut dyn FnMut(&MenuSnapshot) -> bool,
    ) -> Result<MenuSnapshot, ControllerError> {
        let deadline = Instant::now() + timeout;
        loop {
            let snap = self.snapshot()?;
            if pred(&snap) || Instant::now() >= deadline {
                return Ok(snap);
            }
            thread::sleep(POLL_SLICE);
        }
    }

    fn close_menus(&mut self, depth: usize) {
        for elem in self.expanded.drain(..).rev() {
            // SAFETY: Best-effort Collapse on previously expanded UIA element.
            if let Ok(unk) = unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) } {
                if let Ok(pat) = unk.cast::<IUIAutomationExpandCollapsePattern>() {
                    unsafe {
                        let _ = pat.Collapse();
                    }
                }
            }
        }

        let rounds = depth.saturating_add(1);
        for _ in 0..rounds {
            let popups = find_same_pid_popups(self.pid, self.hwnd);
            for phwnd in &popups {
                send_escape(*phwnd);
            }
            send_escape(self.hwnd);
            thread::sleep(Duration::from_millis(50));
            if find_same_pid_popups(self.pid, self.hwnd).is_empty() {
                break;
            }
        }
    }
}

fn walk_element(
    walker: &IUIAutomationTreeWalker,
    elem: IUIAutomationElement,
    depth: usize,
    under_redacted: bool,
) -> (MenuNode, CapturedNode) {
    // SAFETY: `elem` is a valid COM UIA element pointer.
    let automation_id = unsafe { elem.CurrentAutomationId() }
        .map(|b| b.to_string())
        .unwrap_or_default();
    let in_redacted = under_redacted || is_redacted_subtree(&automation_id);

    // Privacy guard: NEVER read caption text Name inside CaptionsScrollViewer or text blocks.
    let name = if in_redacted || is_redacted_node(&automation_id) {
        String::new()
    } else {
        // SAFETY: `elem` is a valid non-caption UIA element pointer.
        unsafe { elem.CurrentName() }
            .map(|b| b.to_string())
            .unwrap_or_default()
    };

    let is_offscreen = read_bool_prop(&elem, UIA_IsOffscreenPropertyId).unwrap_or(false);
    let has_invoke = if in_redacted {
        false
    } else {
        read_bool_prop(&elem, UIA_IsInvokePatternAvailablePropertyId).unwrap_or(false)
    };
    let expand = if in_redacted {
        None
    } else {
        read_expand_state(&elem)
    };
    let toggle = if in_redacted {
        None
    } else {
        read_toggle_state(&elem)
    };

    let mut children = Vec::new();
    let mut cap_children = Vec::new();
    if !in_redacted && depth < MAX_TREE_DEPTH {
        // SAFETY: `walker` and `elem` are valid UIA COM objects.
        let mut child_opt = unsafe { walker.GetFirstChildElement(&elem) }.ok();
        while let Some(child) = child_opt {
            // SAFETY: `walker` and `child` are valid UIA COM objects.
            let next = unsafe { walker.GetNextSiblingElement(&child) }.ok();
            let (child_node, child_cap) = walk_element(walker, child, depth + 1, false);
            children.push(child_node);
            cap_children.push(child_cap);
            child_opt = next;
        }
    }

    let node = MenuNode {
        automation_id,
        name,
        is_offscreen,
        has_invoke,
        expand,
        toggle,
        children,
    };
    let cap = CapturedNode {
        element: elem,
        children: cap_children,
    };
    (node, cap)
}

fn read_expand_state(elem: &IUIAutomationElement) -> Option<ExpandVal> {
    if !read_bool_prop(elem, UIA_IsExpandCollapsePatternAvailablePropertyId).unwrap_or(false) {
        return None;
    }
    // SAFETY: Element advertises ExpandCollapsePattern availability.
    let unk = unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) }.ok()?;
    let pat: IUIAutomationExpandCollapsePattern = unk.cast().ok()?;
    // SAFETY: Valid `IUIAutomationExpandCollapsePattern` COM interface.
    let state = unsafe { pat.CurrentExpandCollapseState() }.ok()?;
    if state == ExpandCollapseState_Collapsed {
        Some(ExpandVal::Collapsed)
    } else if state == ExpandCollapseState_Expanded {
        Some(ExpandVal::Expanded)
    } else if state == ExpandCollapseState_PartiallyExpanded {
        Some(ExpandVal::PartiallyExpanded)
    } else {
        Some(ExpandVal::LeafNode)
    }
}

fn read_toggle_state(elem: &IUIAutomationElement) -> Option<ToggleVal> {
    if !read_bool_prop(elem, UIA_IsTogglePatternAvailablePropertyId).unwrap_or(false) {
        return None;
    }
    // SAFETY: Element advertises TogglePattern availability.
    let unk = unsafe { elem.GetCurrentPattern(UIA_TogglePatternId) }.ok()?;
    let pat: IUIAutomationTogglePattern = unk.cast().ok()?;
    // SAFETY: Valid `IUIAutomationTogglePattern` COM interface.
    let state = unsafe { pat.CurrentToggleState() }.ok()?;
    if state == ToggleState_On {
        Some(ToggleVal::On)
    } else if state == ToggleState_Off {
        Some(ToggleVal::Off)
    } else {
        Some(ToggleVal::Indeterminate)
    }
}

fn read_bool_prop(
    elem: &IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Option<bool> {
    // SAFETY: `elem` is a valid COM UIA element pointer.
    let variant = unsafe { elem.GetCurrentPropertyValue(prop_id) }.ok()?;
    bool::try_from(&variant).ok()
}

const HIDDEN_MIN_POSITION: POINT = POINT {
    x: -32_000,
    y: -32_000,
};

/// Builds the `WINDOWPLACEMENT` used by `rehide` for both reveal strategies so a minimized
/// `WS_EX_TOOLWINDOW` stays parked off-screen at `(-32000, -32000)` while preserving the
/// pre-reveal `rcNormalPosition`.
fn build_rehide_placement(saved: WINDOWPLACEMENT, _strategy: RevealStrategy) -> WINDOWPLACEMENT {
    let mut wp = saved;
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    wp.flags |= WPF_SETMINPOSITION;
    wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
    wp.ptMinPosition = HIDDEN_MIN_POSITION;
    wp
}

/// Computes the 1- or 2-step `SetWindowPlacement` sequence to re-hide a temporarily revealed
/// window without flashing it at its saved on-screen `rcNormalPosition`:
/// 1. If `current` is available, minimize in place using `current`'s `rcNormalPosition`.
/// 2. Apply `saved`'s `rcNormalPosition` while already minimized (`SW_SHOWMINNOACTIVE`).
fn rehide_steps(
    current: Option<WINDOWPLACEMENT>,
    saved: WINDOWPLACEMENT,
    strategy: RevealStrategy,
) -> Vec<WINDOWPLACEMENT> {
    let mut steps = Vec::with_capacity(2);
    if let Some(cur) = current {
        steps.push(build_rehide_placement(cur, strategy));
    }
    steps.push(build_rehide_placement(saved, strategy));
    steps
}

fn get_window_placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut wp = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `wp` is initialized with its exact byte size as required by Win32.
    unsafe { GetWindowPlacement(hwnd, &mut wp) }
        .ok()
        .map(|()| wp)
}

fn send_escape(hwnd: HWND) {
    if !is_hwnd_alive(hwnd) {
        return;
    }
    let vk = WPARAM(VK_ESCAPE);
    // SAFETY: Posting WM_KEYDOWN / WM_KEYUP for VK_ESCAPE to a live HWND owned by LiveCaptions.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, vk, LPARAM(0));
        let _ = PostMessageW(Some(hwnd), WM_KEYUP, vk, LPARAM(0));
    }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid stack output pointer.
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

struct EnumPopupsCtx {
    target_pid: u32,
    main_hwnd: HWND,
    popups: Vec<HWND>,
}

fn find_same_pid_popups(pid: u32, main_hwnd: HWND) -> Vec<HWND> {
    let mut ctx = EnumPopupsCtx {
        target_pid: pid,
        main_hwnd,
        popups: Vec::new(),
    };
    let lparam = LPARAM((&mut ctx as *mut EnumPopupsCtx) as isize);
    // SAFETY: `enum_popups_proc` accesses `ctx` only during synchronous `EnumWindows`.
    unsafe {
        let _ = EnumWindows(Some(enum_popups_proc), lparam);
    }
    ctx.popups
}

unsafe extern "system" fn enum_popups_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 == 0 {
        return BOOL(0);
    }
    // SAFETY: `lparam` points to a valid `EnumPopupsCtx` owned by `find_same_pid_popups`.
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumPopupsCtx) };
    if hwnd != ctx.main_hwnd
        && window_pid(hwnd) == ctx.target_pid
        // SAFETY: `IsWindowVisible` safely inspects visibility of an enumerated HWND.
        && unsafe { IsWindowVisible(hwnd).as_bool() }
    {
        ctx.popups.push(hwnd);
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[derive(Clone, Copy)]
    enum Naming {
        AutomationIds,
        IdsWithoutNames,
        IdsWithGermanNames,
        KoreanOnly,
        EnglishOnly,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Layout {
        /// `PreferencesButton` holds `MicrophoneMenuFlyoutItem`.
        Win25H2,
        /// `AudioSourceMenuFlyoutSubItem` holds the mic item; `PreferencesButton` stays without it.
        Win26H2,
        /// `PreferencesMenuFlyoutSubItem` holds `LegacyMicrophoneMenuFlyoutItem`.
        Legacy,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Submenu {
        AudioSource,
        Preferences,
    }

    struct FakeMenuBackend {
        naming: Naming,
        layout: Layout,
        hidden: bool,
        stage: usize,
        expanded: Option<Submenu>,
        mic_on: bool,
        system_audio_on: bool,
        auto_close_on_toggle: bool,
        missing_prefs: bool,
        missing_mic: bool,
        scripted: VecDeque<MenuSnapshot>,
        last: MenuSnapshot,
        toggle_calls: usize,
        trace: Vec<String>,
    }

    impl FakeMenuBackend {
        fn new(naming: Naming, hidden: bool, mic_on: bool) -> Self {
            Self {
                naming,
                layout: Layout::Win25H2,
                hidden,
                stage: 0,
                expanded: None,
                mic_on,
                system_audio_on: true,
                auto_close_on_toggle: true,
                missing_prefs: false,
                missing_mic: false,
                scripted: VecDeque::new(),
                last: MenuSnapshot::default(),
                toggle_calls: 0,
                trace: Vec::new(),
            }
        }

        fn with_layout(naming: Naming, layout: Layout) -> Self {
            Self {
                layout,
                ..Self::new(naming, false, false)
            }
        }

        /// `(AutomationId, Name)` of a menu entry as this naming exposes it.
        fn label(&self, aid: &str, korean: &str, english: &str) -> (String, String) {
            let (aid, name) = match self.naming {
                Naming::AutomationIds => (aid, korean),
                Naming::IdsWithoutNames => (aid, ""),
                Naming::IdsWithGermanNames => (aid, "Deutscher Eintrag"),
                Naming::KoreanOnly => ("", korean),
                Naming::EnglishOnly => ("", english),
            };
            (aid.to_string(), name.to_string())
        }

        fn audio_source_label(&self) -> (String, String) {
            self.label(
                "AudioSourceMenuFlyoutSubItem",
                "오디오 원본",
                "Audio source",
            )
        }

        fn prefs_label(&self) -> (String, String) {
            let aid = match self.layout {
                Layout::Legacy => "PreferencesMenuFlyoutSubItem",
                Layout::Win25H2 | Layout::Win26H2 => PREFERENCES_AID,
            };
            self.label(aid, "기본 설정", "Preferences")
        }

        fn mic_label(&self) -> (String, String) {
            let aid = match self.layout {
                Layout::Legacy => "LegacyMicrophoneMenuFlyoutItem",
                Layout::Win25H2 | Layout::Win26H2 => MICROPHONE_AID,
            };
            self.label(aid, "마이크 오디오 포함", "Include microphone audio")
        }

        fn system_audio_label(&self) -> (String, String) {
            self.label(
                "SystemAudioMenuFlyoutItem",
                "시스템 오디오 포함",
                "Include system audio",
            )
        }

        fn submenu_node(&self, submenu: Submenu) -> MenuNode {
            let (automation_id, name) = match submenu {
                Submenu::AudioSource => self.audio_source_label(),
                Submenu::Preferences => self.prefs_label(),
            };
            MenuNode {
                automation_id,
                name,
                expand: Some(if self.stage >= 2 && self.expanded == Some(submenu) {
                    ExpandVal::Expanded
                } else {
                    ExpandVal::Collapsed
                }),
                ..Default::default()
            }
        }

        fn build(&self) -> MenuSnapshot {
            let (set_aid, set_name) = self.label(SETTINGS_AID, "설정", "Settings");
            let main = MenuNode {
                automation_id: String::new(),
                name: "라이브 캡션".to_string(),
                children: vec![
                    MenuNode {
                        automation_id: "CaptionsScrollViewer".to_string(),
                        name: "SettingsButton".to_string(),
                        has_invoke: true,
                        ..Default::default()
                    },
                    MenuNode {
                        automation_id: set_aid,
                        name: set_name,
                        has_invoke: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };

            let flyout = |children| MenuNode {
                automation_id: "SettingsMenuFlyout".to_string(),
                children,
                ..Default::default()
            };
            let toggle_node = |(automation_id, name): (String, String), on: bool| MenuNode {
                automation_id,
                name,
                toggle: Some(if on { ToggleVal::On } else { ToggleVal::Off }),
                ..Default::default()
            };

            let mut popups = Vec::new();
            if self.stage >= 1 && !self.missing_prefs {
                let mut children = Vec::new();
                if self.layout == Layout::Win26H2 {
                    children.push(self.submenu_node(Submenu::AudioSource));
                }
                children.push(self.submenu_node(Submenu::Preferences));
                popups.push(flyout(children));
            }
            if self.stage >= 2 {
                let mic_submenu = match self.layout {
                    Layout::Win26H2 => Submenu::AudioSource,
                    Layout::Win25H2 | Layout::Legacy => Submenu::Preferences,
                };
                let mut children = Vec::new();
                if self.expanded == Some(Submenu::AudioSource) {
                    children.push(toggle_node(self.system_audio_label(), self.system_audio_on));
                }
                if self.expanded == Some(mic_submenu) && !self.missing_mic {
                    children.push(toggle_node(self.mic_label(), self.mic_on));
                }
                popups.push(flyout(children));
            }

            MenuSnapshot { main, popups }
        }

        /// Next scripted snapshot, or the live menu once the script is used up.
        fn next_snapshot(&mut self) -> MenuSnapshot {
            self.last = self.scripted.pop_front().unwrap_or_else(|| self.build());
            self.last.clone()
        }

        fn label_at(&self, locator: &Locator) -> (String, String) {
            let node = resolve_node(&self.last, locator).expect("locator resolves");
            (node.automation_id.clone(), node.name.clone())
        }
    }

    impl MenuBackend for FakeMenuBackend {
        fn is_hidden(&self) -> bool {
            self.hidden
        }

        fn reveal(&mut self, strategy: RevealStrategy) -> Result<(), ControllerError> {
            self.trace.push(format!("reveal:{strategy:?}"));
            self.hidden = false;
            Ok(())
        }

        fn rehide(&mut self, strategy: RevealStrategy) {
            self.trace.push(format!("rehide:{strategy:?}"));
            self.hidden = true;
        }

        fn snapshot(&mut self) -> Result<MenuSnapshot, ControllerError> {
            Ok(self.next_snapshot())
        }

        fn activate(&mut self, locator: &Locator) -> Result<(), ControllerError> {
            match locator.action {
                ActionKind::Invoke => {
                    self.trace.push("invoke".to_string());
                    if self.stage < 1 {
                        self.stage = 1;
                    }
                }
                ActionKind::Expand => {
                    self.trace.push("expand".to_string());
                    let target = self.label_at(locator);
                    self.expanded = Some(if target == self.audio_source_label() {
                        Submenu::AudioSource
                    } else {
                        assert_eq!(target, self.prefs_label());
                        Submenu::Preferences
                    });
                    if self.stage < 2 {
                        self.stage = 2;
                    }
                }
                ActionKind::Toggle => return self.toggle(locator),
            }
            Ok(())
        }

        fn toggle(&mut self, locator: &Locator) -> Result<(), ControllerError> {
            self.trace.push("toggle".to_string());
            self.toggle_calls += 1;
            let target = self.label_at(locator);
            if target == self.system_audio_label() {
                self.system_audio_on = !self.system_audio_on;
            } else {
                assert_eq!(target, self.mic_label());
                self.mic_on = !self.mic_on;
            }
            if self.auto_close_on_toggle {
                self.stage = 0;
            }
            Ok(())
        }

        fn wait_until(
            &mut self,
            _timeout: Duration,
            pred: &mut dyn FnMut(&MenuSnapshot) -> bool,
        ) -> Result<MenuSnapshot, ControllerError> {
            loop {
                let snap = self.next_snapshot();
                if pred(&snap) || self.scripted.is_empty() {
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
    fn cap1_reads_and_toggles_via_automation_id_korean_and_english_fallbacks() {
        for naming in [
            Naming::AutomationIds,
            Naming::KoreanOnly,
            Naming::EnglishOnly,
        ] {
            let mut backend = FakeMenuBackend::new(naming, false, false);
            assert!(!read_include_microphone_with_backend(
                &mut backend,
                RevealStrategy::Restore,
                Duration::from_millis(50)
            )
            .expect("read off"));
            assert_eq!(backend.stage, 0);

            set_include_microphone_with_backend(
                &mut backend,
                true,
                RevealStrategy::Restore,
                Duration::from_millis(50),
            )
            .expect("set on");
            assert!(backend.mic_on);
            assert_eq!(backend.toggle_calls, 1);
            assert_eq!(backend.stage, 0);

            // Already on -> no redundant Toggle().
            set_include_microphone_with_backend(
                &mut backend,
                true,
                RevealStrategy::Restore,
                Duration::from_millis(50),
            )
            .expect("idempotent set on");
            assert_eq!(backend.toggle_calls, 1);
        }
    }

    #[test]
    fn cap1_hidden_window_reveals_closes_menus_and_rehides_even_on_error() {
        for strategy in [RevealStrategy::Restore, RevealStrategy::Offscreen] {
            let mut ok = FakeMenuBackend::new(Naming::AutomationIds, true, false);
            ok.auto_close_on_toggle = false;
            set_include_microphone_with_backend(&mut ok, true, strategy, Duration::from_millis(50))
                .expect("hidden set on");
            assert!(ok.hidden);
            assert_eq!(
                ok.trace,
                vec![
                    format!("reveal:{strategy:?}"),
                    "invoke".to_string(),
                    "expand".to_string(),
                    "toggle".to_string(),
                    "close:2".to_string(),
                    format!("rehide:{strategy:?}"),
                ]
            );

            let mut err_b = FakeMenuBackend::new(Naming::AutomationIds, true, false);
            err_b.missing_prefs = true;
            let err = read_include_microphone_with_backend(
                &mut err_b,
                strategy,
                Duration::from_millis(50),
            )
            .expect_err("missing prefs fails");
            assert!(err.to_string().contains("PreferencesButton"));
            assert!(err_b.hidden);
            assert_eq!(
                err_b.trace,
                vec![
                    format!("reveal:{strategy:?}"),
                    "invoke".to_string(),
                    "close:1".to_string(),
                    format!("rehide:{strategy:?}"),
                ]
            );
        }
    }

    #[test]
    fn cap1_default_reveal_strategy_is_offscreen() {
        assert_eq!(DEFAULT_REVEAL_STRATEGY, RevealStrategy::Offscreen);
        assert_eq!(RevealStrategy::default(), RevealStrategy::Offscreen);
    }

    #[test]
    fn cap1_rehide_pins_minimized_position_offscreen() {
        let orig_rect = RECT {
            left: 96,
            top: 18,
            right: 3744,
            bottom: 138,
        };
        let saved = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            flags: Default::default(),
            showCmd: 2,
            ptMinPosition: POINT { x: 0, y: 2049 },
            ptMaxPosition: POINT { x: -1, y: -1 },
            rcNormalPosition: orig_rect,
        };

        for strategy in [RevealStrategy::Restore, RevealStrategy::Offscreen] {
            let wp = build_rehide_placement(saved, strategy);
            assert_eq!(wp.length, size_of::<WINDOWPLACEMENT>() as u32);
            assert_ne!(
                wp.flags.0 & WPF_SETMINPOSITION.0,
                0,
                "WPF_SETMINPOSITION must be set for {strategy:?}"
            );
            assert_eq!(wp.showCmd, SW_SHOWMINNOACTIVE.0 as u32);
            assert_eq!(wp.ptMinPosition.x, -32_000);
            assert_eq!(wp.ptMinPosition.y, -32_000);
            assert_eq!(wp.rcNormalPosition.left, orig_rect.left);
            assert_eq!(wp.rcNormalPosition.top, orig_rect.top);
            assert_eq!(wp.rcNormalPosition.right, orig_rect.right);
            assert_eq!(wp.rcNormalPosition.bottom, orig_rect.bottom);
        }
    }

    #[test]
    fn cap1_rehide_minimizes_in_place_before_restoring_normal_rect() {
        let cur_rect = RECT {
            left: -1650,
            top: -1050,
            right: -750,
            bottom: -750,
        };
        let saved_rect = RECT {
            left: 1200,
            top: 900,
            right: 2100,
            bottom: 1200,
        };
        let current = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            flags: Default::default(),
            showCmd: SW_SHOWNOACTIVATE.0 as u32,
            ptMinPosition: POINT {
                x: -32_000,
                y: -32_000,
            },
            ptMaxPosition: POINT { x: -1, y: -1 },
            rcNormalPosition: cur_rect,
        };
        let saved = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            flags: Default::default(),
            showCmd: 2,
            ptMinPosition: POINT {
                x: -32_000,
                y: -32_000,
            },
            ptMaxPosition: POINT { x: -1, y: -1 },
            rcNormalPosition: saved_rect,
        };

        for strategy in [RevealStrategy::Restore, RevealStrategy::Offscreen] {
            let two = rehide_steps(Some(current), saved, strategy);
            assert_eq!(two.len(), 2);
            for wp in &two {
                assert_ne!(wp.flags.0 & WPF_SETMINPOSITION.0, 0);
                assert_eq!(wp.ptMinPosition.x, -32_000);
                assert_eq!(wp.ptMinPosition.y, -32_000);
                assert_eq!(wp.showCmd, SW_SHOWMINNOACTIVE.0 as u32);
            }
            assert_eq!(two[0].rcNormalPosition.left, cur_rect.left);
            assert_eq!(two[0].rcNormalPosition.top, cur_rect.top);
            assert_eq!(two[0].rcNormalPosition.right, cur_rect.right);
            assert_eq!(two[0].rcNormalPosition.bottom, cur_rect.bottom);
            assert_eq!(two[1].rcNormalPosition.left, saved_rect.left);
            assert_eq!(two[1].rcNormalPosition.top, saved_rect.top);
            assert_eq!(two[1].rcNormalPosition.right, saved_rect.right);
            assert_eq!(two[1].rcNormalPosition.bottom, saved_rect.bottom);

            let one = rehide_steps(None, saved, strategy);
            assert_eq!(one.len(), 1);
            let expected = build_rehide_placement(saved, strategy);
            assert_eq!(one[0].flags, expected.flags);
            assert_eq!(one[0].showCmd, expected.showCmd);
            assert_eq!(one[0].ptMinPosition.x, expected.ptMinPosition.x);
            assert_eq!(one[0].ptMinPosition.y, expected.ptMinPosition.y);
            assert_eq!(one[0].rcNormalPosition.left, expected.rcNormalPosition.left);
            assert_eq!(one[0].rcNormalPosition.top, expected.rcNormalPosition.top);
            assert_eq!(
                one[0].rcNormalPosition.right,
                expected.rcNormalPosition.right
            );
            assert_eq!(
                one[0].rcNormalPosition.bottom,
                expected.rcNormalPosition.bottom
            );
        }
    }

    #[test]
    fn lf_t5_auto_close_on_toggle_does_not_reopen_and_returns_prev() {
        let mut backend = FakeMenuBackend::new(Naming::AutomationIds, true, false);
        backend.auto_close_on_toggle = true;

        let prev = set_include_microphone_with_backend(
            &mut backend,
            true,
            RevealStrategy::Offscreen,
            Duration::from_millis(50),
        )
        .expect("single-pass enable");
        assert!(!prev);
        assert!(backend.mic_on);
        assert!(backend.hidden);
        assert_eq!(
            backend
                .trace
                .iter()
                .filter(|s| s.as_str() == "invoke")
                .count(),
            1,
            "must not reopen menu when flyout auto-closes on toggle: {:?}",
            backend.trace
        );
        assert_eq!(
            backend
                .trace
                .iter()
                .filter(|s| s.as_str() == "expand")
                .count(),
            1,
            "must not re-expand preferences on auto-close: {:?}",
            backend.trace
        );
        assert_eq!(backend.toggle_calls, 1);

        // Calling again when already enabled returns Ok(true) with no toggle.
        let prev2 = set_include_microphone_with_backend(
            &mut backend,
            true,
            RevealStrategy::Offscreen,
            Duration::from_millis(50),
        )
        .expect("already enabled");
        assert!(prev2);
        assert_eq!(backend.toggle_calls, 1);
    }

    #[test]
    fn mf_t1_26h2_audio_source_submenu_reads_and_sets_mic() {
        for naming in [
            Naming::IdsWithoutNames,
            Naming::KoreanOnly,
            Naming::EnglishOnly,
        ] {
            let mut backend = FakeMenuBackend::with_layout(naming, Layout::Win26H2);
            assert!(!read_include_microphone_with_backend(
                &mut backend,
                RevealStrategy::Offscreen,
                Duration::from_millis(50),
            )
            .expect("read off"));
            assert_eq!(backend.trace, ["invoke", "expand", "close:2"]);

            backend.trace.clear();
            let prev = set_include_microphone_with_backend(
                &mut backend,
                true,
                RevealStrategy::Offscreen,
                Duration::from_millis(50),
            )
            .expect("set on");
            assert!(!prev);
            assert!(backend.mic_on);
            assert!(backend.system_audio_on, "system audio must stay on");
            assert_eq!(backend.trace, ["invoke", "expand", "toggle"]);
        }
    }

    #[test]
    fn mf_t2_legacy_mic_item_under_preferences() {
        let mut backend = FakeMenuBackend::with_layout(Naming::IdsWithGermanNames, Layout::Legacy);
        let prev = set_include_microphone_with_backend(
            &mut backend,
            true,
            RevealStrategy::Offscreen,
            Duration::from_millis(50),
        )
        .expect("set on");
        assert!(!prev);
        assert!(backend.mic_on);
        assert_eq!(backend.trace, ["invoke", "expand", "toggle"]);
    }

    #[test]
    fn mf_t3_missing_mic_item_names_submenu_and_rehides() {
        let mut backend = FakeMenuBackend::with_layout(Naming::AutomationIds, Layout::Win26H2);
        backend.hidden = true;
        backend.missing_mic = true;
        let err = set_include_microphone_with_backend(
            &mut backend,
            true,
            RevealStrategy::Offscreen,
            Duration::from_millis(50),
        )
        .expect_err("mic item is missing");
        assert!(
            err.to_string().contains("AudioSourceMenuFlyoutSubItem"),
            "{err}"
        );
        assert!(backend.hidden);
        assert_eq!(
            backend.trace,
            [
                "reveal:Offscreen",
                "invoke",
                "expand",
                "close:2",
                "rehide:Offscreen"
            ]
        );
    }

    #[test]
    fn mf_t4_delayed_audio_source_after_preferences_picks_audio_source() {
        for already_open in [false, true] {
            let mut backend = FakeMenuBackend::with_layout(Naming::AutomationIds, Layout::Win26H2);
            let closed = backend.build();
            backend.stage = 1;
            let full = backend.build();
            let mut prefs_only = full.clone();
            prefs_only.popups[0].children.remove(0);
            backend.stage = usize::from(already_open);

            let initial = if already_open {
                prefs_only.clone()
            } else {
                closed
            };
            backend.scripted = VecDeque::from([initial, prefs_only, full]);

            set_include_microphone_with_backend(
                &mut backend,
                true,
                RevealStrategy::Offscreen,
                MENU_WAIT_TIMEOUT,
            )
            .expect("settles onto AudioSource");
            assert!(backend.mic_on);
            assert!(backend.expanded == Some(Submenu::AudioSource));
            let expected: &[&str] = if already_open {
                &["expand", "toggle"]
            } else {
                &["invoke", "expand", "toggle"]
            };
            assert_eq!(backend.trace, expected);
        }
    }
}
