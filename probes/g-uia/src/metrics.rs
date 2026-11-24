//! Process CPU time and working set measurement via Win32 APIs.

use std::mem::size_of;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Snapshot of the current process's CPU times (in 100ns ticks).
#[derive(Debug, Clone, Copy, Default)]
pub struct CpuTimes {
    /// Kernel-mode CPU time in 100-nanosecond intervals.
    pub kernel_100ns: u64,
    /// User-mode CPU time in 100-nanosecond intervals.
    pub user_100ns: u64,
}

impl CpuTimes {
    /// Returns total (kernel + user) CPU time in milliseconds.
    pub fn total_ms(self) -> f64 {
        (self.kernel_100ns + self.user_100ns) as f64 / 10_000.0
    }

    /// Returns kernel CPU time in milliseconds.
    pub fn kernel_ms(self) -> f64 {
        self.kernel_100ns as f64 / 10_000.0
    }

    /// Returns user CPU time in milliseconds.
    pub fn user_ms(self) -> f64 {
        self.user_100ns as f64 / 10_000.0
    }

    /// Computes elapsed CPU time between `earlier` and `self`.
    pub fn saturating_sub(self, earlier: Self) -> Self {
        Self {
            kernel_100ns: self.kernel_100ns.saturating_sub(earlier.kernel_100ns),
            user_100ns: self.user_100ns.saturating_sub(earlier.user_100ns),
        }
    }
}

/// Snapshot of the current process's memory usage in bytes.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemorySnapshot {
    /// Current working set size in bytes.
    pub working_set_bytes: usize,
    /// Peak working set size in bytes.
    pub peak_working_set_bytes: usize,
    /// Private commit (PagefileUsage) in bytes.
    pub private_bytes: usize,
}

/// Queries the current process's kernel and user CPU time using `GetProcessTimes`.
pub fn current_cpu_times() -> Result<CpuTimes, String> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();

    // SAFETY: `GetCurrentProcess` returns a valid pseudo-handle and all FILETIME pointers
    // point to initialized stack locals for the duration of the call.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .map_err(|e| format!("GetProcessTimes failed: {e}"))?;

    Ok(CpuTimes {
        kernel_100ns: filetime_to_u64(kernel),
        user_100ns: filetime_to_u64(user),
    })
}

/// Queries the current process's working set and private bytes using `GetProcessMemoryInfo`.
pub fn current_memory() -> Result<MemorySnapshot, String> {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };

    // SAFETY: `GetCurrentProcess` returns a valid pseudo-handle, `counters` is properly
    // sized and initialized with `cb = size_of::<PROCESS_MEMORY_COUNTERS>()`.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    }
    .map_err(|e| format!("GetProcessMemoryInfo failed: {e}"))?;

    Ok(MemorySnapshot {
        working_set_bytes: counters.WorkingSetSize,
        peak_working_set_bytes: counters.PeakWorkingSetSize,
        private_bytes: counters.PagefileUsage,
    })
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_times_delta_and_ms_conversion() {
        let start = CpuTimes {
            kernel_100ns: 10_000,
            user_100ns: 20_000,
        };
        let end = CpuTimes {
            kernel_100ns: 25_000,
            user_100ns: 50_000,
        };
        let delta = end.saturating_sub(start);
        assert!((delta.kernel_ms() - 1.5).abs() < 1e-9);
        assert!((delta.user_ms() - 3.0).abs() < 1e-9);
        assert!((delta.total_ms() - 4.5).abs() < 1e-9);
    }

    #[test]
    fn current_process_metrics_are_readable() {
        let cpu = current_cpu_times().expect("GetProcessTimes should succeed");
        let mem = current_memory().expect("GetProcessMemoryInfo should succeed");
        assert!(cpu.total_ms() >= 0.0);
        assert!(mem.working_set_bytes > 0);
        assert!(mem.peak_working_set_bytes >= mem.working_set_bytes);
    }
}
