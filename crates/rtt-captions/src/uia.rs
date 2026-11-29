//! UI Automation reader for `CaptionsTextBlock` inside `LiveCaptionsDesktopWindow` (T1.3).
//!
//! Calling sequence for locating `CaptionsTextBlock` and reading its `Name` property via the
//! `windows` crate follows the Windows UI Automation COM interface pattern (`CUIAutomation` ->
//! `ElementFromHandle` -> `FindFirst(TreeScope_Descendants, AutomationId="CaptionsTextBlock")`
//! -> `CurrentName`), with element caching and re-acquisition on error.
//!
//! Observed Windows 11 Live Captions behavior (verified via `--dump-tree` and G-UIA):
//! - While silent/idle before the first audio arrives, Live Captions exposes
//!   `ReadyToCaptionTextBlock` in its UIA tree and does not instantiate `CaptionsTextBlock`
//!   until speech is detected.
//! - Once speech arrives, `CaptionsTextBlock` appears and streams caption text via `Name`.
//! - Therefore, an alive `LiveCaptionsDesktopWindow` without `CaptionsTextBlock` yet returns
//!   `Ok(String::new())` (matching `LiveCaptionsHandler.cs`'s `?? string.Empty`), while a
//!   missing/dead HWND returns `Err(UiaError::WindowLost)`.

use std::thread;
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use thiserror::Error;
use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    TreeScope_Descendants, UIA_AutomationIdPropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

/// AutomationId of the active Live Captions text block element.
pub const CAPTIONS_AUTOMATION_ID: &str = "CaptionsTextBlock";

/// AutomationId shown by Windows 11 Live Captions while idle/waiting for audio.
pub const READY_AUTOMATION_ID: &str = "ReadyToCaptionTextBlock";

const ELEMENT_RETRY_INTERVAL: Duration = Duration::from_millis(150);
const IDLE_LOOKUP_INTERVAL: Duration = Duration::from_millis(200);
const STOP_POLL_SLICE: Duration = Duration::from_millis(50);

/// Errors returned by [`UiaCaptionReader`].
#[derive(Debug, Error)]
pub enum UiaError {
    /// COM or UI Automation initialization failed.
    #[error("UI Automation initialization error: {0}")]
    Com(String),
    /// The target Live Captions window is no longer valid.
    #[error("LiveCaptionsDesktopWindow disappeared")]
    WindowLost,
    /// Neither `CaptionsTextBlock` nor `ReadyToCaptionTextBlock` appeared before timeout.
    #[error("Live Captions UIA tree not ready: {0}")]
    ElementNotFound(String),
    /// Reading `CurrentName()` failed on an existing element.
    #[error("failed to read CaptionsTextBlock Name: {0}")]
    ReadFailed(String),
    /// Shutdown was requested via [`StopToken`] while waiting for readiness.
    #[error("stopped while waiting for Live Captions UIA readiness")]
    Stopped,
}

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn init_mta() -> Result<Self, UiaError> {
        // SAFETY: Initializes COM MTA on the calling thread; matched 1:1 with `CoUninitialize`
        // in `Drop` when initialization succeeds.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self { initialized: true })
        } else {
            Err(UiaError::Com(format!("CoInitializeEx failed: {hr:?}")))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: Paired with the successful `CoInitializeEx` call on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Cached UI Automation reader for `CaptionsTextBlock`.
pub struct UiaCaptionReader {
    _com: ComGuard,
    automation: IUIAutomation,
    captions_condition: IUIAutomationCondition,
    ready_condition: IUIAutomationCondition,
    cached_element: Option<IUIAutomationElement>,
    last_lookup_at: Option<Instant>,
}

impl UiaCaptionReader {
    /// Initializes COM (MTA) and creates an `IUIAutomation` instance with cached property
    /// conditions for `CaptionsTextBlock` and `ReadyToCaptionTextBlock`.
    pub fn new() -> Result<Self, UiaError> {
        let com = ComGuard::init_mta()?;

        // SAFETY: COM is initialized on this thread; `CUIAutomation` is a standard Windows
        // in-process COM class.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| UiaError::Com(format!("CoCreateInstance(CUIAutomation): {e}")))?;

        let captions_val = VARIANT::from(BSTR::from(CAPTIONS_AUTOMATION_ID));
        // SAFETY: `automation` is a valid `IUIAutomation` COM pointer and `captions_val` holds
        // a valid BSTR VARIANT.
        let captions_condition = unsafe {
            automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &captions_val)
        }
        .map_err(|e| UiaError::Com(format!("CreatePropertyCondition(captions): {e}")))?;

        let ready_val = VARIANT::from(BSTR::from(READY_AUTOMATION_ID));
        // SAFETY: `automation` is a valid `IUIAutomation` COM pointer and `ready_val` holds a
        // valid BSTR VARIANT.
        let ready_condition =
            unsafe { automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &ready_val) }
                .map_err(|e| UiaError::Com(format!("CreatePropertyCondition(ready): {e}")))?;

        Ok(Self {
            _com: com,
            automation,
            captions_condition,
            ready_condition,
            cached_element: None,
            last_lookup_at: None,
        })
    }

    /// Waits up to `timeout` (honoring `stop`) until `LiveCaptionsDesktopWindow`'s XAML UIA tree
    /// exposes either `CaptionsTextBlock` (audio active or prior captions present) or
    /// `ReadyToCaptionTextBlock` (idle/listening with no audio yet).
    ///
    /// Re-queries `LiveCaptionsDesktopWindow` on each retry in case `LiveCaptions.exe` recreates
    /// its top-level HWND during startup. Returns `(latest_hwnd, initial_text)`.
    pub fn wait_for_first_read(
        &mut self,
        initial_hwnd: HWND,
        timeout: Duration,
        stop: &StopToken,
    ) -> Result<(HWND, String), UiaError> {
        let start = Instant::now();
        self.invalidate_cache();
        let mut hwnd = initial_hwnd;

        loop {
            if stop.is_stopped() {
                return Err(UiaError::Stopped);
            }

            if let Some(current) = crate::controller::find_live_captions_window() {
                hwnd = current;
            }

            let last_err = if is_hwnd_alive(hwnd) {
                match self.try_find_captions_element(hwnd) {
                    Ok(Some(elem)) => match read_element_name(&elem) {
                        Ok(text) => {
                            self.cached_element = Some(elem);
                            return Ok((hwnd, text));
                        }
                        Err(err) => err.to_string(),
                    },
                    Ok(None) => {
                        if self.has_ready_element(hwnd).unwrap_or(false) {
                            return Ok((hwnd, String::new()));
                        }
                        "waiting for CaptionsTextBlock or ReadyToCaptionTextBlock".to_string()
                    }
                    Err(err) => err.to_string(),
                }
            } else {
                "window handle not alive".to_string()
            };

            if start.elapsed() >= timeout {
                return Err(UiaError::ElementNotFound(format!(
                    "timed out after {timeout:?} (last_err: {last_err})"
                )));
            }

            sleep_with_stop(ELEMENT_RETRY_INTERVAL, stop);
        }
    }

    /// Reads the current `Name` of `CaptionsTextBlock` using the cached element, re-acquiring
    /// the element if the cached read fails.
    ///
    /// Returns `Ok(String::new())` when the Live Captions window is alive and responsive but
    /// `CaptionsTextBlock` has not appeared yet (silent/idle state). Returns
    /// `Err(UiaError::WindowLost)` if the window has closed.
    pub fn read_text(&mut self, hwnd: HWND) -> Result<String, UiaError> {
        if !is_hwnd_alive(hwnd) {
            self.invalidate_cache();
            return Err(UiaError::WindowLost);
        }

        if let Some(elem) = &self.cached_element {
            if let Ok(text) = read_element_name(elem) {
                return Ok(text);
            }
            // Cached element became stale (e.g. Live Captions reset its text block); re-acquire.
            self.cached_element = None;
            self.last_lookup_at = None;
        }

        // Throttle full UIA tree lookups while silent/idle waiting for `CaptionsTextBlock` to
        // appear so idle CPU stays minimal.
        if let Some(last) = self.last_lookup_at {
            if last.elapsed() < IDLE_LOOKUP_INTERVAL {
                return Ok(String::new());
            }
        }
        self.last_lookup_at = Some(Instant::now());

        if !is_hwnd_alive(hwnd) {
            return Err(UiaError::WindowLost);
        }

        match self.try_find_captions_element(hwnd)? {
            Some(elem) => {
                let text = read_element_name(&elem)?;
                self.cached_element = Some(elem);
                Ok(text)
            }
            None => Ok(String::new()),
        }
    }

    /// Reads the `Name` property of `ReadyToCaptionTextBlock` if present in `hwnd`.
    ///
    /// Used by diagnostic probes (such as P-L1) to inspect Live Captions' startup language
    /// guidance banner without logging spoken captions.
    pub fn read_ready_guidance(&self, hwnd: HWND) -> Result<Option<String>, UiaError> {
        if !is_hwnd_alive(hwnd) {
            return Err(UiaError::WindowLost);
        }
        // SAFETY: `self.automation` is valid and `hwnd` is alive.
        let root = unsafe { self.automation.ElementFromHandle(hwnd) }
            .map_err(|e| UiaError::ElementNotFound(format!("ElementFromHandle: {e}")))?;

        // SAFETY: `root` and `self.ready_condition` are valid UIA COM objects.
        match unsafe { root.FindFirst(TreeScope_Descendants, &self.ready_condition) } {
            Ok(elem) => read_element_name(&elem).map(Some),
            Err(err) if err.code().0 == 0 => Ok(None),
            Err(err) => Err(UiaError::ElementNotFound(format!(
                "FindFirst(ready): {err}"
            ))),
        }
    }

    /// Drops the cached `IUIAutomationElement`, forcing re-acquisition on the next read.
    pub fn invalidate_cache(&mut self) {
        self.cached_element = None;
        self.last_lookup_at = None;
    }

    /// Dumps non-empty `AutomationId` values in the Live Captions window tree for diagnostics
    /// (specification section 10, U3). Never includes caption text content.
    pub fn dump_automation_ids(&self, hwnd: HWND) -> Result<Vec<String>, UiaError> {
        if !is_hwnd_alive(hwnd) {
            return Err(UiaError::WindowLost);
        }

        // SAFETY: `self.automation` is valid and `hwnd` was checked alive.
        let root = unsafe { self.automation.ElementFromHandle(hwnd) }
            .map_err(|e| UiaError::ElementNotFound(format!("ElementFromHandle: {e}")))?;
        // SAFETY: `self.automation` is valid; `RawViewWalker` returns a standard UIA tree walker.
        let walker = unsafe { self.automation.RawViewWalker() }
            .map_err(|e| UiaError::Com(format!("RawViewWalker: {e}")))?;

        let mut ids = Vec::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            // SAFETY: `node` is a valid `IUIAutomationElement`.
            if let Ok(aid) = unsafe { node.CurrentAutomationId() } {
                let s = aid.to_string();
                if !s.is_empty() {
                    ids.push(s);
                }
            }
            // SAFETY: Traversing raw UIA tree children via valid `walker` and `node`.
            let mut child = unsafe { walker.GetFirstChildElement(&node) }.ok();
            while let Some(c) = child {
                // SAFETY: `walker` and sibling element `c` are valid UIA COM objects.
                let next = unsafe { walker.GetNextSiblingElement(&c) }.ok();
                stack.push(c);
                child = next;
            }
        }
        Ok(ids)
    }

    /// Returns `true` when `hwnd` exposes either `CaptionsTextBlock` or `ReadyToCaptionTextBlock`.
    ///
    /// Used by [`crate::first_run::ConsentHelper`] to detect when Live Captions has finished
    /// consent and speech-pack preparation without duplicating UIA tree lookups (L-2).
    pub(crate) fn has_caption_or_ready_element(&self, hwnd: HWND) -> Result<bool, UiaError> {
        if !is_hwnd_alive(hwnd) {
            return Err(UiaError::WindowLost);
        }
        if self.try_find_captions_element(hwnd)?.is_some() {
            return Ok(true);
        }
        self.has_ready_element(hwnd)
    }

    fn try_find_captions_element(
        &self,
        hwnd: HWND,
    ) -> Result<Option<IUIAutomationElement>, UiaError> {
        // SAFETY: `self.automation` is a valid COM interface pointer and `hwnd` is alive.
        let root = unsafe { self.automation.ElementFromHandle(hwnd) }.map_err(|_| {
            if is_hwnd_alive(hwnd) {
                UiaError::ElementNotFound("ElementFromHandle failed".to_string())
            } else {
                UiaError::WindowLost
            }
        })?;

        // SAFETY: `root` and `self.captions_condition` are valid UIA COM objects.
        // Note: `FindFirst` returns `Err(S_OK)` (code 0) in `windows-rs` when the COM call
        // succeeds with a NULL output element (not found yet in the tree).
        match unsafe { root.FindFirst(TreeScope_Descendants, &self.captions_condition) } {
            Ok(elem) => Ok(Some(elem)),
            Err(err) if err.code().0 == 0 => Ok(None),
            Err(err) => {
                if !is_hwnd_alive(hwnd) {
                    Err(UiaError::WindowLost)
                } else {
                    Err(UiaError::ElementNotFound(format!("FindFirst: {err}")))
                }
            }
        }
    }

    fn has_ready_element(&self, hwnd: HWND) -> Result<bool, UiaError> {
        // SAFETY: `self.automation` is valid and `hwnd` is alive.
        let root = unsafe { self.automation.ElementFromHandle(hwnd) }
            .map_err(|e| UiaError::ElementNotFound(format!("ElementFromHandle: {e}")))?;

        // SAFETY: `root` and `self.ready_condition` are valid UIA COM objects.
        match unsafe { root.FindFirst(TreeScope_Descendants, &self.ready_condition) } {
            Ok(_) => Ok(true),
            Err(err) if err.code().0 == 0 => Ok(false),
            Err(err) => Err(UiaError::ElementNotFound(format!(
                "FindFirst(ready): {err}"
            ))),
        }
    }
}

fn read_element_name(elem: &IUIAutomationElement) -> Result<String, UiaError> {
    // SAFETY: `elem` is a valid `IUIAutomationElement` COM pointer.
    let bstr = unsafe { elem.CurrentName() }.map_err(|e| UiaError::ReadFailed(e.to_string()))?;
    Ok(bstr.to_string())
}

pub(crate) fn is_hwnd_alive(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: `IsWindow` safely validates any HWND without side effects.
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

pub(crate) fn sleep_with_stop(duration: Duration, stop: &StopToken) {
    let deadline = Instant::now() + duration;
    while !stop.is_stopped() {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        thread::sleep(remaining.min(STOP_POLL_SLICE));
    }
}
