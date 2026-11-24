//! Windows UI Automation reader for `LiveCaptionsDesktopWindow` / `CaptionsTextBlock`.

use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, BSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
    UIA_IsOffscreenPropertyId, UIA_IsTextPattern2AvailablePropertyId,
    UIA_IsTextPatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId,
    UIA_LiveSettingPropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, IsWindow, PostMessageW, ShowWindow, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
};

use crate::stats::{classify_name, NameKind};

/// Startup timing details recorded when attaching to Live Captions.
#[derive(Debug, Clone)]
pub struct StartupReport {
    /// Whether this probe launched `LiveCaptions.exe` (vs attaching to an existing instance).
    pub launched_by_us: bool,
    /// Time elapsed from lookup start until `LiveCaptionsDesktopWindow` was found.
    pub window_found_ms: f64,
    /// Time elapsed from lookup start until `CaptionsTextBlock` was found.
    pub element_found_ms: f64,
    /// Time elapsed from lookup start until the first `CurrentName()` read succeeded.
    pub first_read_ms: f64,
    /// Byte length of the first read's Name property.
    pub first_read_len: usize,
    /// Classification of the first read's Name property (no caption text).
    pub first_read_kind: NameKind,
    /// Whether the window was minimized at the time of attachment.
    pub initially_minimized: bool,
}

/// UIA metadata queried from `CaptionsTextBlock` to evaluate event-subscription feasibility.
#[derive(Debug, Clone)]
pub struct ElementCapabilities {
    /// UIA ControlType ID (e.g., 50020 = Text).
    pub control_type_id: i32,
    /// Whether `TextPattern` is exposed by the element.
    pub text_pattern_available: bool,
    /// Whether `TextPattern2` is exposed by the element.
    pub text_pattern2_available: bool,
    /// Whether `ValuePattern` is exposed by the element.
    pub value_pattern_available: bool,
    /// UIA LiveSetting enum value (0 = Off, 1 = Polite, 2 = Assertive).
    pub live_setting: i32,
    /// Whether UIA reports the element as offscreen.
    pub is_offscreen: bool,
}

/// Result of checking reads while the Live Captions window is normal vs minimized.
#[derive(Debug, Clone)]
pub struct MinimizedCheckReport {
    /// Whether the check ran (skipped if Live Captions was already running before the probe).
    pub ran: bool,
    /// Successful reads out of attempts while not minimized.
    pub normal_successes: u32,
    /// Total read attempts while not minimized.
    pub normal_attempts: u32,
    /// Average read latency in ms while not minimized.
    pub normal_avg_ms: Option<f64>,
    /// Whether `IsIconic` reported true during the minimized phase.
    pub confirmed_iconic: bool,
    /// Whether UIA reported `IsOffscreen` during the minimized phase.
    pub minimized_is_offscreen: Option<bool>,
    /// Successful reads out of attempts while minimized.
    pub minimized_successes: u32,
    /// Total read attempts while minimized.
    pub minimized_attempts: u32,
    /// Average read latency in ms while minimized.
    pub minimized_avg_ms: Option<f64>,
    /// Last observed Name length while minimized.
    pub minimized_len: Option<usize>,
    /// Last observed Name classification while minimized.
    pub minimized_kind: Option<NameKind>,
    /// Successful reads after restoring the window.
    pub restored_successes: u32,
    /// Total read attempts after restoring the window.
    pub restored_attempts: u32,
}

/// RAII guard for COM initialization on the current thread.
struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn init_mta() -> Result<Self, String> {
        // SAFETY: Initializing COM on the current thread with COINIT_MULTITHREADED.
        // `CoUninitialize` is called in `Drop` only when initialization succeeded.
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
            // SAFETY: Paired 1:1 with the successful `CoInitializeEx` call on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Active UI Automation session bound to Windows Live Captions.
pub struct LiveCaptionsSession {
    _com: ComGuard,
    automation: IUIAutomation,
    condition: IUIAutomationCondition,
    hwnd: HWND,
    cached_element: Option<IUIAutomationElement>,
    launched_by_us: bool,
    child: Option<Child>,
}

impl LiveCaptionsSession {
    /// Connects to an existing `LiveCaptionsDesktopWindow` or launches `LiveCaptions.exe`
    /// and waits up to `timeout` for the window and `CaptionsTextBlock` to become readable.
    pub fn connect(timeout: Duration) -> Result<(Self, StartupReport), String> {
        let start = Instant::now();
        let com = ComGuard::init_mta()?;

        // SAFETY: COM is initialized on this thread; `CUIAutomation` is a standard Windows
        // in-process COM class implementing `IUIAutomation`.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(CUIAutomation) failed: {e}"))?;

        let prop_val = VARIANT::from(BSTR::from("CaptionsTextBlock"));
        // SAFETY: `automation` is a valid `IUIAutomation` interface pointer and `prop_val`
        // is a valid BSTR VARIANT for `UIA_AutomationIdPropertyId`.
        let condition =
            unsafe { automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &prop_val) }
                .map_err(|e| format!("CreatePropertyCondition failed: {e}"))?;

        let mut launched_by_us = false;
        let mut child: Option<Child> = None;

        let hwnd = match find_live_captions_window() {
            Some(existing) => existing,
            None => {
                let spawned = Command::new("LiveCaptions.exe")
                    .spawn()
                    .map_err(|e| format!("failed to launch LiveCaptions.exe: {e}"))?;
                launched_by_us = true;
                child = Some(spawned);

                wait_for_window(start, timeout).ok_or_else(|| {
                    "timed out waiting for LiveCaptionsDesktopWindow after launching LiveCaptions.exe"
                        .to_string()
                })?
            }
        };
        let window_found_ms = start.elapsed().as_secs_f64() * 1000.0;

        let mut session = Self {
            _com: com,
            automation,
            condition,
            hwnd,
            cached_element: None,
            launched_by_us,
            child,
        };

        let element = wait_for_element(&session.automation, &session.condition, start, timeout)
            .ok_or_else(|| {
                "timed out waiting for CaptionsTextBlock element in LiveCaptionsDesktopWindow"
                    .to_string()
            })?;
        let element_found_ms = start.elapsed().as_secs_f64() * 1000.0;
        session.cached_element = Some(element);

        let first_text = session.read_cached_or_reacquire()?.0;
        let first_read_ms = start.elapsed().as_secs_f64() * 1000.0;

        let report = StartupReport {
            launched_by_us,
            window_found_ms,
            element_found_ms,
            first_read_ms,
            first_read_len: first_text.len(),
            first_read_kind: classify_name(&first_text),
            initially_minimized: is_window_minimized(session.hwnd),
        };

        Ok((session, report))
    }

    /// Reads `CaptionsTextBlock` Name using the cached element, re-acquiring on error.
    /// Returns `(text, reacquired)`.
    pub fn read_cached_or_reacquire(&mut self) -> Result<(String, bool), String> {
        if let Some(elem) = &self.cached_element {
            if let Ok(name) = read_element_name(elem) {
                return Ok((name, false));
            }
        }

        // Cached element was missing or returned an error: refresh HWND and re-find element.
        self.cached_element = None;
        let hwnd = find_live_captions_window()
            .ok_or_else(|| "LiveCaptionsDesktopWindow not found during re-acquire".to_string())?;
        self.hwnd = hwnd;

        let elem = find_captions_text_block(&self.automation, &self.condition, hwnd)?;
        let name = read_element_name(&elem)?;
        self.cached_element = Some(elem);
        Ok((name, true))
    }

    /// Inspects UIA metadata properties on the cached `CaptionsTextBlock` element.
    pub fn inspect_capabilities(&mut self) -> Result<ElementCapabilities, String> {
        if self.cached_element.is_none() {
            let _ = self.read_cached_or_reacquire()?;
        }
        let elem = self
            .cached_element
            .as_ref()
            .ok_or_else(|| "CaptionsTextBlock element not cached".to_string())?;

        Ok(ElementCapabilities {
            control_type_id: read_i32_property(elem, UIA_ControlTypePropertyId)?,
            text_pattern_available: read_bool_property(elem, UIA_IsTextPatternAvailablePropertyId)?,
            text_pattern2_available: read_bool_property(
                elem,
                UIA_IsTextPattern2AvailablePropertyId,
            )?,
            value_pattern_available: read_bool_property(
                elem,
                UIA_IsValuePatternAvailablePropertyId,
            )?,
            live_setting: read_i32_property(elem, UIA_LiveSettingPropertyId)?,
            is_offscreen: read_bool_property(elem, UIA_IsOffscreenPropertyId)?,
        })
    }

    /// Tests reading while normal vs minimized. Only runs if this probe launched `LiveCaptions.exe`.
    pub fn check_minimized_behavior(&mut self, keep_minimized: bool) -> MinimizedCheckReport {
        if !self.launched_by_us {
            return MinimizedCheckReport {
                ran: false,
                normal_successes: 0,
                normal_attempts: 0,
                normal_avg_ms: None,
                confirmed_iconic: false,
                minimized_is_offscreen: None,
                minimized_successes: 0,
                minimized_attempts: 0,
                minimized_avg_ms: None,
                minimized_len: None,
                minimized_kind: None,
                restored_successes: 0,
                restored_attempts: 0,
            };
        }

        let normal_attempts = 10u32;
        let mut normal_successes = 0u32;
        let mut normal_total_us = 0u128;
        for _ in 0..normal_attempts {
            let t0 = Instant::now();
            if self.read_cached_or_reacquire().is_ok() {
                normal_total_us += t0.elapsed().as_micros();
                normal_successes += 1;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let normal_avg_ms = (normal_successes > 0)
            .then(|| (normal_total_us as f64 / f64::from(normal_successes)) / 1000.0);

        // SAFETY: `self.hwnd` belongs to the `LiveCaptions.exe` instance launched by this probe.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
        }
        thread::sleep(Duration::from_millis(300));
        let confirmed_iconic = is_window_minimized(self.hwnd);

        let minimized_attempts = 10u32;
        let mut minimized_successes = 0u32;
        let mut minimized_total_us = 0u128;
        let mut minimized_len = None;
        let mut minimized_kind = None;
        for _ in 0..minimized_attempts {
            let t0 = Instant::now();
            if let Ok((text, _)) = self.read_cached_or_reacquire() {
                minimized_total_us += t0.elapsed().as_micros();
                minimized_successes += 1;
                minimized_len = Some(text.len());
                minimized_kind = Some(classify_name(&text));
            }
            thread::sleep(Duration::from_millis(50));
        }
        let minimized_avg_ms = (minimized_successes > 0)
            .then(|| (minimized_total_us as f64 / f64::from(minimized_successes)) / 1000.0);
        let minimized_is_offscreen = self
            .cached_element
            .as_ref()
            .and_then(|elem| read_bool_property(elem, UIA_IsOffscreenPropertyId).ok());

        // SAFETY: Restoring the window launched by this probe to confirm read recovery.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
        }
        thread::sleep(Duration::from_millis(300));

        let restored_attempts = 5u32;
        let mut restored_successes = 0u32;
        for _ in 0..restored_attempts {
            if self.read_cached_or_reacquire().is_ok() {
                restored_successes += 1;
            }
            thread::sleep(Duration::from_millis(50));
        }

        if keep_minimized {
            // SAFETY: Keeping our own launched window minimized during the long poll avoids
            // obstructing the user's active desktop.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            }
            thread::sleep(Duration::from_millis(200));
        }

        MinimizedCheckReport {
            ran: true,
            normal_successes,
            normal_attempts,
            normal_avg_ms,
            confirmed_iconic,
            minimized_is_offscreen,
            minimized_successes,
            minimized_attempts,
            minimized_avg_ms,
            minimized_len,
            minimized_kind,
            restored_successes,
            restored_attempts,
        }
    }

    /// Returns whether this probe launched `LiveCaptions.exe`.
    pub fn launched_by_us(&self) -> bool {
        self.launched_by_us
    }

    /// Closes the `LiveCaptions.exe` window if and only if this probe launched it.
    fn close_if_launched(&mut self) {
        if !self.launched_by_us {
            return;
        }
        self.cached_element = None;

        // SAFETY: `self.hwnd` belongs to the instance we launched. `WM_CLOSE` requests graceful exit.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            // SAFETY: Checking whether our launched window handle is still alive.
            let alive = unsafe { IsWindow(Some(self.hwnd)).as_bool() };
            if !alive {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }

        if let Some(child) = self.child.as_mut() {
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        self.launched_by_us = false;
    }
}

impl Drop for LiveCaptionsSession {
    fn drop(&mut self) {
        self.close_if_launched();
    }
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

fn is_window_minimized(hwnd: HWND) -> bool {
    // SAFETY: `IsIconic` is safe to call on any HWND; returns FALSE if invalid.
    unsafe { IsIconic(hwnd).as_bool() }
}

fn wait_for_window(start: Instant, timeout: Duration) -> Option<HWND> {
    while start.elapsed() < timeout {
        if let Some(hwnd) = find_live_captions_window() {
            return Some(hwnd);
        }
        thread::sleep(Duration::from_millis(50));
    }
    None
}

fn wait_for_element(
    automation: &IUIAutomation,
    condition: &IUIAutomationCondition,
    start: Instant,
    timeout: Duration,
) -> Option<IUIAutomationElement> {
    while start.elapsed() < timeout {
        if let Some(hwnd) = find_live_captions_window() {
            if let Ok(elem) = find_captions_text_block(automation, condition, hwnd) {
                return Some(elem);
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    None
}

fn find_captions_text_block(
    automation: &IUIAutomation,
    condition: &IUIAutomationCondition,
    hwnd: HWND,
) -> Result<IUIAutomationElement, String> {
    // SAFETY: `automation` is a valid COM interface and `hwnd` is a top-level window handle.
    let root = unsafe { automation.ElementFromHandle(hwnd) }
        .map_err(|e| format!("ElementFromHandle failed: {e}"))?;

    // SAFETY: `root` and `condition` are valid UIA COM objects.
    unsafe { root.FindFirst(TreeScope_Descendants, condition) }
        .map_err(|e| format!("FindFirst(CaptionsTextBlock) failed: {e}"))
}

fn read_element_name(elem: &IUIAutomationElement) -> Result<String, String> {
    // SAFETY: `elem` is a valid `IUIAutomationElement` COM pointer.
    let bstr = unsafe { elem.CurrentName() }.map_err(|e| format!("CurrentName failed: {e}"))?;
    Ok(bstr.to_string())
}

fn read_i32_property(
    elem: &IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Result<i32, String> {
    // SAFETY: `elem` is a valid `IUIAutomationElement` COM pointer.
    let variant = unsafe { elem.GetCurrentPropertyValue(prop_id) }
        .map_err(|e| format!("GetCurrentPropertyValue({prop_id:?}) failed: {e}"))?;
    i32::try_from(&variant).map_err(|e| format!("VARIANT->i32 conversion failed: {e}"))
}

fn read_bool_property(
    elem: &IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Result<bool, String> {
    // SAFETY: `elem` is a valid `IUIAutomationElement` COM pointer.
    let variant = unsafe { elem.GetCurrentPropertyValue(prop_id) }
        .map_err(|e| format!("GetCurrentPropertyValue({prop_id:?}) failed: {e}"))?;
    bool::try_from(&variant).map_err(|e| format!("VARIANT->bool conversion failed: {e}"))
}
