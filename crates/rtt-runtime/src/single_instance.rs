//! Single-instance enforcement using a Windows named mutex (T0.8).
//!
//! Only this module uses `unsafe` in `rtt-runtime` (per C-RT-6).

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

/// Default named mutex identifier for the RTT application.
pub const DEFAULT_MUTEX_NAME: &str = "Local\\RTT_SingleInstance_Mutex_v1";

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
}
