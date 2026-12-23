//! Windows Live Captions window discovery, launching, bounds fixing, and hiding (T1.1–T1.2).
//!
//! Window bounds recovery (`fix_window_bounds`) and hide/restore style toggling (`WS_EX_TOOLWINDOW`
//! + `SW_MINIMIZE`) are adapted from `SakiRinn/LiveCaptions-Translator`:
//! - Source: <https://github.com/SakiRinn/LiveCaptions-Translator>
//! - File: `src/utils/LiveCaptionsHandler.cs`
//! - License: Apache-2.0
//!
//! Unlike the reference implementation, this controller NEVER terminates pre-existing
//! `LiveCaptions.exe` instances on startup or shutdown: it only closes an instance that it
//! launched itself, and only restores window visibility if it hid an already-running instance.

use std::io::ErrorKind;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use thiserror::Error;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowLongW, GetWindowPlacement, GetWindowRect, IsIconic, IsWindow, MoveWindow,
    PostMessageW, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPlacement, ShowWindow,
    GWL_EXSTYLE, LWA_ALPHA, SW_RESTORE, SW_SHOWMINNOACTIVE, WINDOWPLACEMENT, WM_CLOSE,
    WPF_SETMINPOSITION, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

/// Win32 class name of the Windows Live Captions top-level window.
pub const LIVE_CAPTIONS_WINDOW_CLASS: &str = "LiveCaptionsDesktopWindow";

/// Executable name of Windows Live Captions.
pub const LIVE_CAPTIONS_EXE: &str = "LiveCaptions.exe";

const LAUNCH_POLL_SLICE: Duration = Duration::from_millis(10);
const STOP_POLL_SLICE: Duration = Duration::from_millis(50);
const HIDDEN_MIN_POSITION: POINT = POINT {
    x: -32_000,
    y: -32_000,
};

/// Errors returned by [`LiveCaptionsController`].
#[derive(Debug, Error)]
pub enum ControllerError {
    /// `LiveCaptions.exe` is not installed or cannot be found on this system (non-retryable).
    #[error("Windows Live Captions is unavailable: {0}")]
    Unavailable(String),
    /// `LiveCaptionsDesktopWindow` did not appear within the startup timeout.
    #[error("timed out waiting for LiveCaptionsDesktopWindow after {0:?}")]
    StartupTimeout(Duration),
    /// Shutdown was requested via [`StopToken`] before attachment completed.
    #[error("stopped while attaching to Live Captions")]
    Stopped,
    /// A Win32 API call failed.
    #[error("Win32 error: {0}")]
    Win32(String),
}

/// Manages lifecycle and visibility of a `LiveCaptionsDesktopWindow` handle.
#[derive(Debug)]
pub struct LiveCaptionsController {
    hwnd: HWND,
    launched_by_us: bool,
    child: Option<Child>,
    hid_window: bool,
    original_ex_style: Option<i32>,
    was_minimized: bool,
}

impl LiveCaptionsController {
    /// Attaches to an existing `LiveCaptionsDesktopWindow` or launches `LiveCaptions.exe`
    /// and waits up to `timeout` (honoring `stop`) for the window to appear.
    pub fn attach_or_launch(timeout: Duration, stop: &StopToken) -> Result<Self, ControllerError> {
        if stop.is_stopped() {
            return Err(ControllerError::Stopped);
        }

        if let Some(hwnd) = find_live_captions_window() {
            let was_minimized = is_window_minimized(hwnd);
            return Ok(Self {
                hwnd,
                launched_by_us: false,
                child: None,
                hid_window: false,
                original_ex_style: None,
                was_minimized,
            });
        }

        let child = match Command::new(LIVE_CAPTIONS_EXE).spawn() {
            Ok(child) => child,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(ControllerError::Unavailable(format!(
                    "{LIVE_CAPTIONS_EXE} not found: {err}"
                )));
            }
            Err(err) => {
                return Err(ControllerError::Win32(format!(
                    "failed to launch {LIVE_CAPTIONS_EXE}: {err}"
                )));
            }
        };

        let start = Instant::now();
        let mut controller = Self {
            hwnd: HWND(std::ptr::null_mut()),
            launched_by_us: true,
            child: Some(child),
            hid_window: false,
            original_ex_style: None,
            was_minimized: false,
        };

        while start.elapsed() < timeout {
            if stop.is_stopped() {
                return Err(ControllerError::Stopped);
            }
            if let Some(hwnd) = find_live_captions_window() {
                controller.hwnd = hwnd;
                controller.was_minimized = is_window_minimized(hwnd);
                return Ok(controller);
            }
            thread::sleep(LAUNCH_POLL_SLICE);
        }

        Err(ControllerError::StartupTimeout(timeout))
    }

    /// Returns the attached `LiveCaptionsDesktopWindow` handle.
    #[must_use]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Re-queries `LiveCaptionsDesktopWindow` and updates the tracked handle if a new window
    /// instance exists (for example, if Live Captions recreated its HWND during startup).
    pub fn refresh_hwnd(&mut self) -> Option<HWND> {
        let hwnd = find_live_captions_window()?;
        self.hwnd = hwnd;
        Some(hwnd)
    }

    /// Returns `true` if this controller launched `LiveCaptions.exe` itself.
    #[must_use]
    pub fn launched_by_us(&self) -> bool {
        self.launched_by_us
    }

    /// Returns `true` if the attached window handle still refers to a live window.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        if self.hwnd.0.is_null() {
            return false;
        }
        // SAFETY: `IsWindow` safely validates any HWND without side effects.
        unsafe { IsWindow(Some(self.hwnd)).as_bool() }
    }

    /// Applies DWM transition suppression and zero-alpha tool-window styling before first UIA read
    /// (LF-H1).
    pub(crate) fn stealth_hide(&mut self) {
        if !self.is_alive() {
            return;
        }
        if self.original_ex_style.is_none() {
            // SAFETY: `self.hwnd` is verified alive above; reading `GWL_EXSTYLE` is safe.
            self.original_ex_style = Some(unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) });
        }
        apply_stealth_to_hwnd(self.hwnd);
        self.hid_window = true;
    }

    /// Ensures minimum bounds, keeps stealth styles, and minimizes the window in place off-screen
    /// without activation or animation (T1.2, LF-H1).
    pub fn fix_and_hide(&mut self) -> Result<(), ControllerError> {
        if !self.is_alive() {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }

        self.fix_window_bounds()?;
        self.stealth_hide();

        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `self.hwnd` is verified alive and `wp.length` matches `WINDOWPLACEMENT`.
        if unsafe { GetWindowPlacement(self.hwnd, &mut wp) }.is_ok() {
            wp.flags |= WPF_SETMINPOSITION;
            wp.ptMinPosition = HIDDEN_MIN_POSITION;
            wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            // SAFETY: Minimizing a valid Live Captions top-level window in place off-screen.
            unsafe {
                let _ = SetWindowPlacement(self.hwnd, &wp);
            }
        } else {
            // SAFETY: Fallback non-activating minimize on a live HWND.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWMINNOACTIVE);
            }
        }
        self.hid_window = true;
        Ok(())
    }

    /// Resizes an undersized (`< 100px`) Live Captions window in place without relocating
    /// off-screen coordinates onto the visible desktop (T1.2, LF-H1).
    pub fn fix_window_bounds(&self) -> Result<(), ControllerError> {
        let mut rect = RECT::default();
        // SAFETY: `self.hwnd` is a top-level HWND and `rect` is an initialized stack local.
        unsafe { GetWindowRect(self.hwnd, &mut rect) }
            .map_err(|e| ControllerError::Win32(format!("GetWindowRect failed: {e}")))?;

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 100 || height < 100 {
            // SAFETY: Resizing an undersized top-level window in place without forcing a repaint.
            unsafe {
                MoveWindow(
                    self.hwnd,
                    rect.left,
                    rect.top,
                    width.max(600),
                    height.max(200),
                    false,
                )
            }
            .map_err(|e| ControllerError::Win32(format!("MoveWindow failed: {e}")))?;
        }
        Ok(())
    }

    /// Restores opacity, window style, DWM transitions, and visibility if this controller hid an
    /// existing instance (LF-H1).
    pub fn restore_if_hidden(&mut self) {
        if !self.hid_window || !self.is_alive() {
            self.hid_window = false;
            return;
        }
        // SAFETY: Restoring full opacity on a live HWND before removing `WS_EX_LAYERED`.
        unsafe {
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        if let Some(orig_style) = self.original_ex_style.take() {
            // SAFETY: Restoring the exact previous `GWL_EXSTYLE` value on a live HWND.
            unsafe {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, orig_style);
            }
        } else {
            // SAFETY: Clearing `WS_EX_TOOLWINDOW | WS_EX_LAYERED` on a live HWND.
            unsafe {
                let current = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongW(
                    self.hwnd,
                    GWL_EXSTYLE,
                    current & !(WS_EX_TOOLWINDOW.0 as i32 | WS_EX_LAYERED.0 as i32),
                );
            }
        }
        let enable_transitions = BOOL::from(false);
        // SAFETY: `self.hwnd` is verified alive and `enable_transitions` is a valid 4-byte `BOOL`.
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const enable_transitions).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
        }
        if !self.was_minimized {
            // SAFETY: Restoring a previously non-minimized window.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
        }
        self.hid_window = false;
    }

    /// Reads whether Windows Live Captions' "Include microphone audio" option is enabled (CAP-1).
    ///
    /// Navigates `SettingsButton` -> `AudioSourceMenuFlyoutSubItem` (older builds:
    /// `PreferencesButton`) -> `MicrophoneMenuFlyoutItem` via UI Automation. If this controller hid
    /// the window, temporarily reveals it without stealing focus (`SW_SHOWNOACTIVATE`) and
    /// re-applies hidden state afterwards even on error.
    pub fn include_microphone(&self) -> Result<bool, ControllerError> {
        crate::mic_menu::win32_include_microphone(self.hwnd, self.hid_window)
    }

    /// Sets Windows Live Captions' "Include microphone audio" option in a single menu pass and
    /// returns the previous value (LF-H2).
    pub fn set_include_microphone_returning_prev(
        &mut self,
        on: bool,
    ) -> Result<bool, ControllerError> {
        crate::mic_menu::win32_set_include_microphone_returning_prev(self.hwnd, self.hid_window, on)
    }

    /// Sets Windows Live Captions' "Include microphone audio" option (CAP-1).
    ///
    /// Reads the current toggle state first, toggles only when it differs from `on`, and closes
    /// opened menus. If this controller hid the window, temporarily reveals it without stealing
    /// focus (`SW_SHOWNOACTIVATE`) and restores the hidden state afterwards even on error.
    pub fn set_include_microphone(&mut self, on: bool) -> Result<(), ControllerError> {
        self.set_include_microphone_returning_prev(on).map(|_| ())
    }

    /// Closes Live Captions so a requested recognition locale change can take effect on restart
    /// (LF-C2). Returns `true` when the window is closed, or `false` if an external instance
    /// stayed alive past the 3-second wait.
    pub fn close_for_restart(&mut self) -> bool {
        if self.launched_by_us {
            self.shutdown();
            return !self.is_alive();
        }
        if self.is_alive() {
            // SAFETY: User explicitly requested a caption language switch; request graceful close.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && self.is_alive() {
                thread::sleep(STOP_POLL_SLICE);
            }
        }
        if !self.is_alive() {
            self.hid_window = false;
            true
        } else {
            false
        }
    }

    /// Releases resources cleanly: closes `LiveCaptions.exe` only if launched by this controller,
    /// otherwise restores visibility if hidden by this controller.
    pub fn shutdown(&mut self) {
        if self.launched_by_us {
            if self.is_alive() {
                // SAFETY: `self.hwnd` belongs to the instance launched by this controller.
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                let deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < deadline && self.is_alive() {
                    thread::sleep(STOP_POLL_SLICE);
                }
            }
            if let Some(child) = self.child.as_mut() {
                if let Ok(None) = child.try_wait() {
                    let _ = child.kill();
                }
                let _ = child.wait();
            }
            self.launched_by_us = false;
            self.hid_window = false;
        } else {
            self.restore_if_hidden();
        }
    }
}

impl Drop for LiveCaptionsController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Disables DWM transitions and styles `hwnd` as a transparent (`alpha = 0`) tool window
/// (LF-H1, LF-H2).
pub(crate) fn apply_stealth_to_hwnd(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let disable = BOOL::from(true);
    // SAFETY: `hwnd` is non-null; `disable` is a valid 4-byte `BOOL` for `DwmSetWindowAttribute`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disable).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            ex_style | WS_EX_TOOLWINDOW.0 as i32 | WS_EX_LAYERED.0 as i32,
        );
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
    }
}

/// Looks up the current `LiveCaptionsDesktopWindow` top-level HWND, if present.
#[must_use]
pub fn find_live_captions_window() -> Option<HWND> {
    // SAFETY: `w!("LiveCaptionsDesktopWindow")` is a static null-terminated UTF-16 literal.
    let hwnd = unsafe { FindWindowW(w!("LiveCaptionsDesktopWindow"), PCWSTR::null()) }.ok()?;
    if hwnd.0.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

fn is_window_minimized(hwnd: HWND) -> bool {
    // SAFETY: `IsIconic` safely inspects window state for any HWND.
    unsafe { IsIconic(hwnd).as_bool() }
}
