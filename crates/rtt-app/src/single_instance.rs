//! Single-instance enforcement using a Windows named mutex (T0.8).
//!
//! Only this module uses `unsafe` in `rtt-app` (per C-RT-6).

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

/// Default named mutex identifier for the RTT application.
pub const DEFAULT_MUTEX_NAME: &str = "Local\\RTT_SingleInstance_Mutex_v1";

/// Default main window title used to locate and focus an existing RTT instance.
pub const DEFAULT_WINDOW_TITLE: &str = "RTT";

/// Outcome of attempting to acquire the single-instance mutex.
#[derive(Debug)]
pub enum InstanceAcquire {
    /// This process owns the single-instance lock for the lifetime of the guard.
    Acquired(SingleInstanceGuard),
    /// Another RTT instance already holds the mutex.
    AlreadyRunning,
}

/// RAII handle holding the Windows named mutex until dropped.
#[derive(Debug)]
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Attempts to acquire the default RTT single-instance mutex.
    pub fn acquire_default() -> io::Result<InstanceAcquire> {
        Self::acquire(DEFAULT_MUTEX_NAME)
    }

    /// Attempts to acquire a named Windows mutex.
    pub fn acquire(name: &str) -> io::Result<InstanceAcquire> {
        let wide = to_wide_null(name);
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 buffer for the duration of the call;
        // `None` security attributes use the default descriptor.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| io::Error::other(format!("CreateMutexW failed: {e}")))?;

        // SAFETY: `GetLastError` reads the calling thread's Win32 last-error code with no preconditions.
        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            // SAFETY: `handle` is a valid handle returned by `CreateMutexW` and is not used afterward.
            let _ = unsafe { CloseHandle(handle) };
            return Ok(InstanceAcquire::AlreadyRunning);
        }

        Ok(InstanceAcquire::Acquired(Self { handle }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: `self.handle` is an owned mutex handle from `CreateMutexW` closed exactly once.
            let _ = unsafe { CloseHandle(self.handle) };
            self.handle = HANDLE::default();
        }
    }
}

/// Brings an existing top-level window with exact title `window_title` to the foreground.
///
/// Returns `true` if a matching window was found, or `false` otherwise.
#[must_use]
pub fn focus_existing_window(window_title: &str) -> bool {
    let wide = to_wide_null(window_title);
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string and `PCWSTR::null()` searches all classes.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }

    // SAFETY: `hwnd` is a window handle returned by `FindWindowW`; Win32 validates stale handles safely.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn unique_mutex_name(tag: &str) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("Local\\RTT_Test_{tag}_{}_{}", std::process::id(), nanos)
    }

    #[test]
    fn single_instance_blocks_second_acquire_until_dropped() {
        let name = unique_mutex_name("single");

        let first = SingleInstanceGuard::acquire(&name).expect("first acquire");
        let guard = match first {
            InstanceAcquire::Acquired(g) => g,
            InstanceAcquire::AlreadyRunning => panic!("expected first acquire to succeed"),
        };

        let second = SingleInstanceGuard::acquire(&name).expect("second acquire");
        assert!(matches!(second, InstanceAcquire::AlreadyRunning));

        drop(guard);

        let third = SingleInstanceGuard::acquire(&name).expect("third acquire after drop");
        assert!(matches!(third, InstanceAcquire::Acquired(_)));
    }

    #[test]
    fn focus_existing_window_returns_false_for_unknown_title() {
        let missing = unique_mutex_name("nonexistent_window_title");
        assert!(!focus_existing_window(&missing));
    }
}
