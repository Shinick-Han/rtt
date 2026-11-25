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
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowLongW, GetWindowRect, IsIconic, IsWindow, MoveWindow, PostMessageW,
    SetWindowLongW, ShowWindow, GWL_EXSTYLE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE, WS_EX_TOOLWINDOW,
};

/// Win32 class name of the Windows Live Captions top-level window.
pub const LIVE_CAPTIONS_WINDOW_CLASS: &str = "LiveCaptionsDesktopWindow";

/// Executable name of Windows Live Captions.
pub const LIVE_CAPTIONS_EXE: &str = "LiveCaptions.exe";

const STOP_POLL_SLICE: Duration = Duration::from_millis(50);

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
            thread::sleep(STOP_POLL_SLICE);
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

    /// Fixes off-screen or undersized window bounds and then minimizes the window with
    /// `WS_EX_TOOLWINDOW` (specification section 7.1, T1.2).
    pub fn fix_and_hide(&mut self) -> Result<(), ControllerError> {
        if !self.is_alive() {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }

        self.fix_window_bounds()?;

        // SAFETY: `self.hwnd` is verified alive above; reading `GWL_EXSTYLE` is safe.
        let ex_style = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) };
        if self.original_ex_style.is_none() {
            self.original_ex_style = Some(ex_style);
        }

        // SAFETY: `self.hwnd` is a valid Live Captions top-level window handle.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex_style | WS_EX_TOOLWINDOW.0 as i32);
        }
        self.hid_window = true;
        Ok(())
    }

    /// Moves the Live Captions window to `(800, 600, 600x200)` if it is off-screen (`x < 0` or
    /// `y < 0`) or smaller than `100px` in either dimension (T1.2).
    pub fn fix_window_bounds(&self) -> Result<(), ControllerError> {
        let mut rect = RECT::default();
        // SAFETY: `self.hwnd` is a top-level HWND and `rect` is an initialized stack local.
        unsafe { GetWindowRect(self.hwnd, &mut rect) }
            .map_err(|e| ControllerError::Win32(format!("GetWindowRect failed: {e}")))?;

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if rect.left < 0 || rect.top < 0 || width < 100 || height < 100 {
            // SAFETY: Moving a valid top-level window to visible on-screen coordinates.
            unsafe { MoveWindow(self.hwnd, 800, 600, 600, 200, true) }
                .map_err(|e| ControllerError::Win32(format!("MoveWindow failed: {e}")))?;
        }
        Ok(())
    }

    /// Restores the window style and visibility if this controller hid an existing instance.
    pub fn restore_if_hidden(&mut self) {
        if !self.hid_window || !self.is_alive() {
            self.hid_window = false;
            return;
        }
        if let Some(orig_style) = self.original_ex_style.take() {
            // SAFETY: Restoring the exact previous `GWL_EXSTYLE` value on a live HWND.
            unsafe {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, orig_style);
            }
        } else {
            // SAFETY: Clearing `WS_EX_TOOLWINDOW` on a live HWND.
            unsafe {
                let current = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongW(
                    self.hwnd,
                    GWL_EXSTYLE,
                    current & !(WS_EX_TOOLWINDOW.0 as i32),
                );
            }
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
    /// Full UIA/registry implementation is completed in P1b once the Live Captions menu tree
    /// dump is captured on the target machine.
    pub fn include_microphone(&self) -> Result<bool, ControllerError> {
        if !self.is_alive() {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }
        Err(ControllerError::Unavailable(
            "Live Captions 마이크 옵션 자동화(CAP-1)는 P1b 메뉴 덤프 결과 반영 전입니다"
                .to_string(),
        ))
    }

    /// Sets Windows Live Captions' "Include microphone audio" option (CAP-1).
    ///
    /// If the window must be shown briefly to interact with its flyout, restores RTT's hidden
    /// state via [`Self::fix_and_hide`] afterwards. Full implementation is completed in P1b.
    pub fn set_include_microphone(&mut self, _on: bool) -> Result<(), ControllerError> {
        if !self.is_alive() {
            return Err(ControllerError::Win32(
                "LiveCaptionsDesktopWindow is no longer valid".to_string(),
            ));
        }
        Err(ControllerError::Unavailable(
            "Live Captions 마이크 옵션 자동화(CAP-1)는 P1b 메뉴 덤프 결과 반영 전입니다"
                .to_string(),
        ))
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
