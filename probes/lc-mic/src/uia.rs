//! Live Windows UI Automation backend for inspecting `LiveCaptionsDesktopWindow`
//! and its settings flyouts/popups.
//!
//! References:
//! - SettingsButton AutomationId + InvokePattern pattern verified in
//!   `SakiRinn/LiveCaptions-Translator` (`src/utils/LiveCaptionsHandler.cs`, Apache-2.0).

use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    ExpandCollapseState_PartiallyExpanded, IUIAutomation, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    ToggleState_Off, ToggleState_On, UIA_ControlTypePropertyId, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_IsEnabledPropertyId, UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, MoveWindow, PostMessageW, SetWindowLongW, ShowWindow, GWL_EXSTYLE,
    SW_MINIMIZE, SW_RESTORE, WM_KEYDOWN, WM_KEYUP, WS_EX_TOOLWINDOW,
};

use crate::tree::{
    control_type_label, count_snapshot_nodes, is_caption_text_automation_id,
    is_redacted_subtree_automation_id, ActivationKind, ExpandKind, NodeLocator, NodePatterns,
    ProbeBackend, ToggleKind, UiNode, WindowTreeSnapshot,
};

const MAX_TREE_DEPTH: usize = 16;
const POPUP_POLL_SLICE: Duration = Duration::from_millis(50);
const POPUP_SETTLE_DELAY: Duration = Duration::from_millis(150);

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn init_mta() -> Result<Self, String> {
        // SAFETY: Initializes COM MTA on the calling thread; paired with CoUninitialize in Drop.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self { initialized: true })
        } else {
            Err(format!("CoInitializeEx failed: {hr:?}"))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: Paired 1:1 with successful CoInitializeEx on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Captures original Live Captions window state so it is always restored on exit.
struct WindowStateGuard {
    hwnd: HWND,
    modified: bool,
    original_ex_style: i32,
    was_minimized: bool,
    original_rect: Option<RECT>,
}

impl WindowStateGuard {
    fn capture(hwnd: HWND) -> Self {
        // SAFETY: `hwnd` is a valid LiveCaptionsDesktopWindow handle.
        let original_ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        // SAFETY: `IsIconic` safely inspects window minimized state.
        let was_minimized = unsafe { IsIconic(hwnd).as_bool() };
        let mut rect = RECT::default();
        // SAFETY: `rect` is an initialized stack local.
        let original_rect = unsafe { GetWindowRect(hwnd, &mut rect) }
            .ok()
            .map(|()| rect);

        Self {
            hwnd,
            modified: false,
            original_ex_style,
            was_minimized,
            original_rect,
        }
    }

    fn apply_rtt_hide(&mut self) {
        if !is_hwnd_alive(self.hwnd) {
            return;
        }
        // SAFETY: Mirrors RTT's `fix_and_hide` (SW_MINIMIZE + WS_EX_TOOLWINDOW) on live HWND.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            SetWindowLongW(
                self.hwnd,
                GWL_EXSTYLE,
                self.original_ex_style | WS_EX_TOOLWINDOW.0 as i32,
            );
        }
        self.modified = true;
    }

    fn restore(&mut self) {
        if !self.modified || !is_hwnd_alive(self.hwnd) {
            self.modified = false;
            return;
        }
        // SAFETY: Restores the exact original ex-style, show state, and rect captured on attach.
        unsafe {
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, self.original_ex_style);
            if self.was_minimized {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            } else {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
                if let Some(r) = self.original_rect {
                    let w = r.right - r.left;
                    let h = r.bottom - r.top;
                    if w > 0 && h > 0 {
                        let _ = MoveWindow(self.hwnd, r.left, r.top, w, h, true);
                    }
                }
            }
        }
        self.modified = false;
    }
}

impl Drop for WindowStateGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

struct CapturedNode {
    element: IUIAutomationElement,
    children: Vec<CapturedNode>,
}

struct CapturedSnapshot {
    snapshot: WindowTreeSnapshot,
    main_tree: CapturedNode,
    popup_trees: Vec<(HWND, CapturedNode)>,
}

/// Live UIA probe backend attached to an existing `LiveCaptionsDesktopWindow`.
pub struct Win32ProbeBackend {
    _com: ComGuard,
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    hwnd: HWND,
    pid: u32,
    wait_timeout: Duration,
    _window_guard: WindowStateGuard,
    last_main_tree: Option<CapturedNode>,
    last_popup_trees: Vec<(HWND, CapturedNode)>,
    expanded_elements: Vec<IUIAutomationElement>,
}

impl Win32ProbeBackend {
    /// Attaches to an already-running `LiveCaptionsDesktopWindow`.
    pub fn attach(hide: bool, wait_timeout: Duration) -> Result<Self, String> {
        let com = ComGuard::init_mta()?;

        let hwnd = find_live_captions_window().ok_or_else(|| {
            "LiveCaptionsDesktopWindow not found (start Windows Live Captions first)".to_string()
        })?;
        let pid = window_pid(hwnd);
        if pid == 0 {
            return Err("failed to query ProcessId of LiveCaptionsDesktopWindow".to_string());
        }

        // SAFETY: COM MTA is initialized on this thread.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(CUIAutomation) failed: {e}"))?;

        // SAFETY: `automation` is a valid `IUIAutomation` COM pointer.
        let walker = unsafe { automation.RawViewWalker() }
            .map_err(|e| format!("RawViewWalker failed: {e}"))?;

        let mut window_guard = WindowStateGuard::capture(hwnd);
        if hide {
            window_guard.apply_rtt_hide();
            thread::sleep(Duration::from_millis(150));
        }

        Ok(Self {
            _com: com,
            automation,
            walker,
            hwnd,
            pid,
            wait_timeout,
            _window_guard: window_guard,
            last_main_tree: None,
            last_popup_trees: Vec::new(),
            expanded_elements: Vec::new(),
        })
    }

    fn resolve_live_element(&self, locator: &NodeLocator) -> Result<IUIAutomationElement, String> {
        let mut current = match locator.popup_index {
            None => self
                .last_main_tree
                .as_ref()
                .ok_or_else(|| "no main window snapshot captured".to_string())?,
            Some(idx) => self
                .last_popup_trees
                .get(idx)
                .map(|(_, tree)| tree)
                .ok_or_else(|| format!("popup index {idx} out of range"))?,
        };
        for &idx in &locator.child_indices {
            current = current
                .children
                .get(idx)
                .ok_or_else(|| format!("child index {idx} out of range"))?;
        }
        Ok(current.element.clone())
    }

    fn capture_tree(&self) -> Result<CapturedSnapshot, String> {
        if !is_hwnd_alive(self.hwnd) {
            return Err("LiveCaptionsDesktopWindow is no longer alive".to_string());
        }

        // SAFETY: `self.automation` is valid and `self.hwnd` is alive.
        let main_elem = unsafe { self.automation.ElementFromHandle(self.hwnd) }
            .map_err(|e| format!("ElementFromHandle(main) failed: {e}"))?;
        let (main_node, main_captured) = walk_element(&self.walker, main_elem, 0, false);

        let popup_hwnds = find_same_pid_popups(self.pid, self.hwnd);
        let mut popups = Vec::new();
        let mut popup_captured = Vec::new();
        for phwnd in popup_hwnds {
            // SAFETY: `self.automation` is valid and `phwnd` was enumerated as visible.
            if let Ok(elem) = unsafe { self.automation.ElementFromHandle(phwnd) } {
                let (node, captured) = walk_element(&self.walker, elem, 0, false);
                popups.push(node);
                popup_captured.push((phwnd, captured));
            }
        }

        let snapshot = WindowTreeSnapshot {
            main_window: main_node,
            popups,
        };
        Ok(CapturedSnapshot {
            snapshot,
            main_tree: main_captured,
            popup_trees: popup_captured,
        })
    }

    fn wait_for_tree_change(&self, prev_total_nodes: usize, prev_popup_count: usize) {
        let deadline = Instant::now() + self.wait_timeout;
        while Instant::now() < deadline {
            if let Ok(cap) = self.capture_tree() {
                if cap.snapshot.popups.len() != prev_popup_count
                    || count_snapshot_nodes(&cap.snapshot) != prev_total_nodes
                {
                    thread::sleep(POPUP_SETTLE_DELAY);
                    return;
                }
            }
            thread::sleep(POPUP_POLL_SLICE);
        }
    }
}

impl ProbeBackend for Win32ProbeBackend {
    fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String> {
        let cap = self.capture_tree()?;
        self.last_main_tree = Some(cap.main_tree);
        self.last_popup_trees = cap.popup_trees;
        Ok(cap.snapshot)
    }

    fn activate(&mut self, locator: &NodeLocator) -> Result<(), String> {
        let prev_total = self
            .last_main_tree
            .as_ref()
            .map(|_| {
                self.capture_tree()
                    .map(|cap| {
                        (
                            count_snapshot_nodes(&cap.snapshot),
                            cap.snapshot.popups.len(),
                        )
                    })
                    .unwrap_or((0, 0))
            })
            .unwrap_or((0, 0));

        let elem = self.resolve_live_element(locator)?;
        match locator.activation {
            ActivationKind::Invoke => {
                // SAFETY: Valid COM UIA element; requesting InvokePattern by standard ID.
                let pattern_unk = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) }
                    .map_err(|e| format!("GetCurrentPattern(Invoke) failed: {e}"))?;
                let invoke: IUIAutomationInvokePattern = pattern_unk
                    .cast()
                    .map_err(|e| format!("cast to IUIAutomationInvokePattern failed: {e}"))?;
                // SAFETY: Valid `IUIAutomationInvokePattern` COM interface.
                unsafe { invoke.Invoke() }.map_err(|e| format!("Invoke() failed: {e}"))?;
            }
            ActivationKind::Expand => {
                // SAFETY: Valid COM UIA element; requesting ExpandCollapsePattern by standard ID.
                let pattern_unk = unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) }
                    .map_err(|e| format!("GetCurrentPattern(ExpandCollapse) failed: {e}"))?;
                let expand: IUIAutomationExpandCollapsePattern =
                    pattern_unk.cast().map_err(|e| {
                        format!("cast to IUIAutomationExpandCollapsePattern failed: {e}")
                    })?;
                // SAFETY: Valid `IUIAutomationExpandCollapsePattern` COM interface.
                unsafe { expand.Expand() }.map_err(|e| format!("Expand() failed: {e}"))?;
                self.expanded_elements.push(elem);
            }
        }

        self.wait_for_tree_change(prev_total.0, prev_total.1);
        Ok(())
    }

    fn close_menus(&mut self, depth: usize) {
        // First collapse any explicitly expanded elements in reverse order.
        for elem in self.expanded_elements.drain(..).rev() {
            // SAFETY: Best-effort Collapse on previously expanded UIA element.
            if let Ok(unk) = unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) } {
                if let Ok(pat) = unk.cast::<IUIAutomationExpandCollapsePattern>() {
                    unsafe {
                        let _ = pat.Collapse();
                    }
                }
            }
        }

        // Send Esc to any visible same-PID popup windows and to the main window to dismiss flyouts.
        let rounds = depth.saturating_add(1);
        for _ in 0..rounds {
            let popups = find_same_pid_popups(self.pid, self.hwnd);
            for phwnd in &popups {
                send_escape(*phwnd);
            }
            send_escape(self.hwnd);
            thread::sleep(Duration::from_millis(60));
            if find_same_pid_popups(self.pid, self.hwnd).is_empty() {
                break;
            }
        }
    }
}

fn send_escape(hwnd: HWND) {
    if !is_hwnd_alive(hwnd) {
        return;
    }
    let vk = WPARAM(usize::from(VK_ESCAPE.0));
    // SAFETY: Posting WM_KEYDOWN / WM_KEYUP for VK_ESCAPE to a live HWND owned by LiveCaptions.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, vk, LPARAM(0));
        let _ = PostMessageW(Some(hwnd), WM_KEYUP, vk, LPARAM(0));
    }
}

fn walk_element(
    walker: &IUIAutomationTreeWalker,
    elem: IUIAutomationElement,
    depth: usize,
    under_redacted_subtree: bool,
) -> (UiNode, CapturedNode) {
    // SAFETY: `elem` is a valid COM UIA element pointer.
    let automation_id = unsafe { elem.CurrentAutomationId() }
        .map(|b| b.to_string())
        .unwrap_or_default();
    let in_redacted = under_redacted_subtree || is_redacted_subtree_automation_id(&automation_id);
    let raw_name = unsafe { elem.CurrentName() }
        .map(|b| b.to_string())
        .unwrap_or_default();
    let name = if in_redacted || is_caption_text_automation_id(&automation_id) {
        format!("[REDACTED len={}]", raw_name.len())
    } else {
        raw_name
    };
    let class_name = unsafe { elem.CurrentClassName() }
        .map(|b| b.to_string())
        .unwrap_or_default();
    let control_type_id = read_i32_prop(&elem, UIA_ControlTypePropertyId).unwrap_or(0);
    let is_enabled = read_bool_prop(&elem, UIA_IsEnabledPropertyId).unwrap_or(false);
    let is_offscreen = read_bool_prop(&elem, UIA_IsOffscreenPropertyId).unwrap_or(false);
    let patterns = read_patterns(&elem);

    let mut ui_children = Vec::new();
    let mut cap_children = Vec::new();
    if depth < MAX_TREE_DEPTH {
        // SAFETY: `walker` and `elem` are valid UIA COM objects.
        let mut child_opt = unsafe { walker.GetFirstChildElement(&elem) }.ok();
        while let Some(child) = child_opt {
            // SAFETY: `walker` and `child` are valid UIA COM objects.
            let next = unsafe { walker.GetNextSiblingElement(&child) }.ok();
            let (child_ui, child_cap) = walk_element(walker, child, depth + 1, in_redacted);
            ui_children.push(child_ui);
            cap_children.push(child_cap);
            child_opt = next;
        }
    }

    let ui_node = UiNode {
        control_type_id,
        control_type_name: control_type_label(control_type_id).to_string(),
        automation_id,
        name,
        class_name,
        is_enabled,
        is_offscreen,
        patterns,
        children: ui_children,
    };
    let captured = CapturedNode {
        element: elem,
        children: cap_children,
    };
    (ui_node, captured)
}

fn read_patterns(elem: &IUIAutomationElement) -> NodePatterns {
    let invoke = read_bool_prop(elem, UIA_IsInvokePatternAvailablePropertyId).unwrap_or(false);
    let value = read_bool_prop(elem, UIA_IsValuePatternAvailablePropertyId).unwrap_or(false);

    let toggle = if read_bool_prop(elem, UIA_IsTogglePatternAvailablePropertyId).unwrap_or(false) {
        // SAFETY: Element advertises TogglePattern availability.
        unsafe { elem.GetCurrentPattern(UIA_TogglePatternId) }
            .ok()
            .and_then(|u| u.cast::<IUIAutomationTogglePattern>().ok())
            .and_then(|p| unsafe { p.CurrentToggleState() }.ok())
            .map(|state| {
                if state == ToggleState_On {
                    ToggleKind::On
                } else if state == ToggleState_Off {
                    ToggleKind::Off
                } else {
                    ToggleKind::Indeterminate
                }
            })
    } else {
        None
    };

    let expand_collapse =
        if read_bool_prop(elem, UIA_IsExpandCollapsePatternAvailablePropertyId).unwrap_or(false) {
            // SAFETY: Element advertises ExpandCollapsePattern availability.
            unsafe { elem.GetCurrentPattern(UIA_ExpandCollapsePatternId) }
                .ok()
                .and_then(|u| u.cast::<IUIAutomationExpandCollapsePattern>().ok())
                .and_then(|p| unsafe { p.CurrentExpandCollapseState() }.ok())
                .map(|state| {
                    if state == ExpandCollapseState_Collapsed {
                        ExpandKind::Collapsed
                    } else if state == ExpandCollapseState_Expanded {
                        ExpandKind::Expanded
                    } else if state == ExpandCollapseState_PartiallyExpanded {
                        ExpandKind::PartiallyExpanded
                    } else {
                        ExpandKind::LeafNode
                    }
                })
        } else {
            None
        };

    let selection_item =
        if read_bool_prop(elem, UIA_IsSelectionItemPatternAvailablePropertyId).unwrap_or(false) {
            // SAFETY: Element advertises SelectionItemPattern availability.
            unsafe { elem.GetCurrentPattern(UIA_SelectionItemPatternId) }
                .ok()
                .and_then(|u| u.cast::<IUIAutomationSelectionItemPattern>().ok())
                .and_then(|p| unsafe { p.CurrentIsSelected() }.ok())
                .map(|b| b.as_bool())
        } else {
            None
        };

    NodePatterns {
        invoke,
        toggle,
        expand_collapse,
        selection_item,
        value,
    }
}

fn read_i32_prop(
    elem: &IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Option<i32> {
    // SAFETY: `elem` is a valid COM UIA element pointer.
    let variant = unsafe { elem.GetCurrentPropertyValue(prop_id) }.ok()?;
    i32::try_from(&variant).ok()
}

fn read_bool_prop(
    elem: &IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Option<bool> {
    // SAFETY: `elem` is a valid COM UIA element pointer.
    let variant = unsafe { elem.GetCurrentPropertyValue(prop_id) }.ok()?;
    bool::try_from(&variant).ok()
}

fn find_live_captions_window() -> Option<HWND> {
    // SAFETY: `w!("LiveCaptionsDesktopWindow")` is a static null-terminated UTF-16 string.
    let hwnd = unsafe { FindWindowW(w!("LiveCaptionsDesktopWindow"), PCWSTR::null()) }.ok()?;
    if hwnd.0.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

fn is_hwnd_alive(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: `IsWindow` safely validates any HWND without side effects.
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid stack u32 output pointer.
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
    // SAFETY: `enum_popups_proc` only accesses `ctx` during the synchronous `EnumWindows` call.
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
        // SAFETY: `IsWindowVisible` safely checks visibility of an enumerated HWND.
        && unsafe { IsWindowVisible(hwnd).as_bool() }
    {
        ctx.popups.push(hwnd);
    }
    BOOL(1)
}
