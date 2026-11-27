//! Terminal lifecycle guard, TTY detection, and panic-safe terminal restoration
//! (docs/tui-plan.md 3.6 & 3.7).

use std::io::{self, IsTerminal, Stdout};
use std::panic::{self, PanicHookInfo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, ThreadId};

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use ratatui::Terminal;

/// Window title applied to the terminal while `rtt` is running (docs/tui-plan.md 3.6).
pub const TERMINAL_TITLE: &str = "RTT";

/// Returns `true` if standard output is attached to an interactive terminal (TTY).
#[must_use]
pub fn is_stdout_terminal() -> bool {
    io::stdout().is_terminal()
}

/// Low-level terminal enter/leave operations abstracted for deterministic Drop/panic tests.
pub trait TerminalOps {
    /// Enters raw mode, switches to the alternate screen, hides the cursor, and sets title.
    fn enter(&mut self) -> io::Result<()>;

    /// Restores the cursor, leaves the alternate screen, disables mouse capture and bracketed
    /// paste, and disables raw mode.
    fn leave(&mut self) -> io::Result<()>;

    /// Enables or disables terminal mouse capture (liveui-plan M-9, M-10, M-12).
    fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()>;
}

/// Production [`TerminalOps`] backed by `ratatui::crossterm`.
///
/// Mouse capture is not enabled on enter; the runner toggles it per frame via
/// [`LiveTerminal::set_mouse_capture`], and restoration always sends [`DisableMouseCapture`] (M-12).
#[derive(Debug, Default)]
pub struct CrosstermOps;

impl CrosstermOps {
    /// Restores stdout from raw mode and alternate screen (safe to call from panic hook).
    pub fn restore_stdout() {
        let mut stdout = io::stdout();
        let _ = execute!(
            stdout,
            DisableMouseCapture,
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}

impl TerminalOps for CrosstermOps {
    fn enter(&mut self) -> io::Result<()> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(
            stdout,
            EnterAlternateScreen,
            Hide,
            SetTitle(TERMINAL_TITLE),
            EnableBracketedPaste
        ) {
            let _ = execute!(stdout, DisableMouseCapture, DisableBracketedPaste);
            let _ = disable_raw_mode();
            return Err(err);
        }
        Ok(())
    }

    fn leave(&mut self) -> io::Result<()> {
        let mut stdout = io::stdout();
        let exec_res = execute!(
            stdout,
            DisableMouseCapture,
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let raw_res = disable_raw_mode();
        exec_res.and(raw_res)
    }

    fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        let mut stdout = io::stdout();
        if enabled {
            execute!(stdout, EnableMouseCapture)
        } else {
            execute!(stdout, DisableMouseCapture)
        }
    }
}

/// RAII guard guaranteeing terminal restoration on normal exit, error return, or panic unwind.
pub struct TerminalGuard<O: TerminalOps> {
    ops: O,
    restored: Arc<AtomicBool>,
    mouse_capture_enabled: bool,
}

impl<O: TerminalOps> TerminalGuard<O> {
    /// Enters terminal mode via `ops` and returns an active [`TerminalGuard`].
    pub fn enter(mut ops: O) -> io::Result<Self> {
        ops.enter()?;
        Ok(Self {
            ops,
            restored: Arc::new(AtomicBool::new(false)),
            mouse_capture_enabled: false,
        })
    }

    /// Returns whether mouse capture is currently enabled on this guard.
    #[must_use]
    pub fn mouse_capture_enabled(&self) -> bool {
        self.mouse_capture_enabled
    }

    /// Toggles terminal mouse capture only when the desired state changes (M-9, M-10).
    pub fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        if self.mouse_capture_enabled == enabled {
            return Ok(());
        }
        self.ops.set_mouse_capture(enabled)?;
        self.mouse_capture_enabled = enabled;
        Ok(())
    }

    /// Returns the shared restoration flag used to coordinate idempotent panic-hook cleanup.
    #[must_use]
    pub fn restored_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.restored)
    }

    /// Restores the terminal explicitly if it has not already been restored, always disabling
    /// mouse capture before leaving the alternate screen (M-12).
    pub fn restore(&mut self) -> io::Result<()> {
        if !self.restored.swap(true, Ordering::AcqRel) {
            self.mouse_capture_enabled = false;
            let mc_res = self.ops.set_mouse_capture(false);
            let leave_res = self.ops.leave();
            return mc_res.and(leave_res);
        }
        Ok(())
    }
}

impl<O: TerminalOps> Drop for TerminalGuard<O> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Decision taken by the TUI panic hook for an incoming panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanicHookAction {
    /// Terminal was already restored (`restored == true`): forward to the previous hook only.
    ForwardOnly,
    /// The active TUI thread panicked: restore terminal once, then forward to the previous hook.
    RestoreAndForward,
    /// Another thread panicked while TUI is active: log to file without touching terminal or stderr.
    SuppressAndLog,
}

/// Pure panic-hook dispatch logic determining whether to restore the terminal, forward to the
/// previous hook, or suppress stderr output and log a background thread panic (R1-1).
pub fn dispatch_panic_hook<R, P, L>(
    tui_thread_id: ThreadId,
    current_thread_id: ThreadId,
    restored: &AtomicBool,
    restore_fn: R,
    prev_hook: P,
    log_bg_panic: L,
) -> PanicHookAction
where
    R: FnOnce(),
    P: FnOnce(),
    L: FnOnce(),
{
    if restored.load(Ordering::Acquire) {
        prev_hook();
        return PanicHookAction::ForwardOnly;
    }

    if current_thread_id == tui_thread_id {
        if !restored.swap(true, Ordering::AcqRel) {
            restore_fn();
        }
        prev_hook();
        PanicHookAction::RestoreAndForward
    } else {
        log_bg_panic();
        PanicHookAction::SuppressAndLog
    }
}

fn format_panic_summary(info: &PanicHookInfo<'_>) -> String {
    let thread_name = thread::current().name().unwrap_or("<unnamed>").to_string();
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "<unknown>".to_string());
    let payload = info.payload();
    let msg = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic payload>".to_string()
    };
    format!("background thread '{thread_name}' panicked at {location}: {msg}")
}

/// Installs a panic hook scoped to `tui_thread_id` (R1-1):
/// - If `restored` is already `true`, forwards to the previous hook without touching the terminal.
/// - If the panicking thread is `tui_thread_id`, restores the terminal once then forwards.
/// - If another thread panics while the TUI is active, leaves the terminal untouched, skips the
///   previous hook (preventing stderr corruption), and logs the panic via `log::error!`.
pub fn install_panic_restore_hook<F>(
    tui_thread_id: ThreadId,
    restored: Arc<AtomicBool>,
    restore_fn: F,
) where
    F: Fn() + Send + Sync + 'static,
{
    let prev = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let current_id = thread::current().id();
        let _ = dispatch_panic_hook(
            tui_thread_id,
            current_id,
            &restored,
            &restore_fn,
            || prev(info),
            || {
                let summary = format_panic_summary(info);
                log::error!(target: "rtt_tui", "{summary}");
            },
        );
    }));
}

/// Production terminal session combining [`TerminalGuard<CrosstermOps>`], panic hook installation,
/// and the `ratatui::Terminal`.
pub struct LiveTerminal {
    guard: TerminalGuard<CrosstermOps>,
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl LiveTerminal {
    /// Enters raw mode + alternate screen, installs the TUI-thread-scoped panic restoration hook,
    /// and constructs a `ratatui::Terminal`.
    pub fn enter() -> io::Result<Self> {
        let guard = TerminalGuard::enter(CrosstermOps)?;
        install_panic_restore_hook(
            thread::current().id(),
            guard.restored_flag(),
            CrosstermOps::restore_stdout,
        );
        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        terminal.clear()?;
        Ok(Self { guard, terminal })
    }

    /// Returns a mutable reference to the underlying `ratatui::Terminal`.
    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }

    /// Toggles terminal mouse capture to match `wants_mouse_capture()` (M-9, M-10).
    pub fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        self.guard.set_mouse_capture(enabled)
    }

    /// Restores the terminal explicitly before dropping.
    pub fn restore(mut self) -> io::Result<()> {
        self.guard.restore()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[derive(Clone)]
    struct MockOps {
        enters: Arc<AtomicUsize>,
        leaves: Arc<AtomicUsize>,
        mouse_enables: Arc<AtomicUsize>,
        mouse_disables: Arc<AtomicUsize>,
    }

    impl MockOps {
        fn new() -> Self {
            Self {
                enters: Arc::new(AtomicUsize::new(0)),
                leaves: Arc::new(AtomicUsize::new(0)),
                mouse_enables: Arc::new(AtomicUsize::new(0)),
                mouse_disables: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl TerminalOps for MockOps {
        fn enter(&mut self) -> io::Result<()> {
            self.enters.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn leave(&mut self) -> io::Result<()> {
            self.leaves.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
            if enabled {
                self.mouse_enables.fetch_add(1, Ordering::AcqRel);
            } else {
                self.mouse_disables.fetch_add(1, Ordering::AcqRel);
            }
            Ok(())
        }
    }

    #[test]
    fn guard_restores_once_on_normal_drop_and_error_return() {
        let ops = MockOps::new();
        {
            let _guard = TerminalGuard::enter(ops.clone()).expect("enter");
            assert_eq!(ops.enters.load(Ordering::Acquire), 1);
            assert_eq!(ops.leaves.load(Ordering::Acquire), 0);
        }
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);

        let ops_err = MockOps::new();
        let res: Result<(), &'static str> = {
            let _guard = TerminalGuard::enter(ops_err.clone()).expect("enter");
            Err("simulated early error")
        };
        assert!(res.is_err());
        assert_eq!(ops_err.leaves.load(Ordering::Acquire), 1);
    }

    #[test]
    fn guard_and_panic_hook_restore_exactly_once_on_panic() {
        let ops = MockOps::new();
        let leaves_hook = Arc::clone(&ops.leaves);

        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let guard = TerminalGuard::enter(ops.clone()).expect("enter");
            let flag = guard.restored_flag();
            // Simulate the exact panic-hook + Drop sequence without mutating global test hooks
            // concurrently across parallel tests: mark restored in panic handler then unwind.
            if !flag.swap(true, Ordering::AcqRel) {
                leaves_hook.fetch_add(1, Ordering::AcqRel);
            }
            let _keep_alive = guard;
            panic!("simulated TUI panic");
        }));

        assert!(result.is_err());
        assert_eq!(
            ops.leaves.load(Ordering::Acquire),
            1,
            "terminal must be restored once (idempotent across hook + Drop)"
        );
    }

    #[test]
    fn guard_restores_on_unwind_drop_without_hook() {
        let ops = MockOps::new();
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let _guard = TerminalGuard::enter(ops.clone()).expect("enter");
            panic!("simulated unwind panic");
        }));
        assert!(result.is_err());
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);
    }

    #[test]
    fn panic_hook_ignores_other_thread_panic_and_keeps_terminal_active() {
        let ops = MockOps::new();
        let guard = TerminalGuard::enter(ops.clone()).expect("enter");
        let tui_tid = thread::current().id();
        let restored = guard.restored_flag();

        let prev_calls = Arc::new(AtomicUsize::new(0));
        let log_calls = Arc::new(AtomicUsize::new(0));
        let leaves_ref = Arc::clone(&ops.leaves);
        let prev_ref = Arc::clone(&prev_calls);
        let log_ref = Arc::clone(&log_calls);
        let restored_bg = Arc::clone(&restored);

        let bg_action = thread::spawn(move || {
            dispatch_panic_hook(
                tui_tid,
                thread::current().id(),
                &restored_bg,
                || {
                    leaves_ref.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    prev_ref.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    log_ref.fetch_add(1, Ordering::AcqRel);
                },
            )
        })
        .join()
        .expect("background thread join");

        assert_eq!(bg_action, PanicHookAction::SuppressAndLog);
        assert_eq!(ops.leaves.load(Ordering::Acquire), 0);
        assert_eq!(prev_calls.load(Ordering::Acquire), 0);
        assert_eq!(log_calls.load(Ordering::Acquire), 1);
        assert!(!restored.load(Ordering::Acquire));

        drop(guard);
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);
        assert!(restored.load(Ordering::Acquire));
    }

    #[test]
    fn panic_hook_restores_once_for_tui_thread_and_forwards_only_after_restore() {
        let ops = MockOps::new();
        let tui_tid = thread::current().id();
        let prev_calls = Arc::new(AtomicUsize::new(0));
        let log_calls = Arc::new(AtomicUsize::new(0));

        let restored_after: Arc<AtomicBool>;
        {
            let guard = TerminalGuard::enter(ops.clone()).expect("enter");
            let restored = guard.restored_flag();
            restored_after = Arc::clone(&restored);

            // (b) TUI thread panic restores once and forwards to previous hook.
            let action = dispatch_panic_hook(
                tui_tid,
                tui_tid,
                &restored,
                || {
                    ops.leaves.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    prev_calls.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    log_calls.fetch_add(1, Ordering::AcqRel);
                },
            );
            assert_eq!(action, PanicHookAction::RestoreAndForward);
            assert_eq!(ops.leaves.load(Ordering::Acquire), 1);
            assert_eq!(prev_calls.load(Ordering::Acquire), 1);
            assert_eq!(log_calls.load(Ordering::Acquire), 0);
            assert!(restored.load(Ordering::Acquire));
        }
        // Guard drop after hook already restored must NOT invoke leave() again.
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);

        // (c) Any panic after restore forwards to prev hook only, with no extra leave().
        let after_tui = dispatch_panic_hook(
            tui_tid,
            tui_tid,
            &restored_after,
            || {
                ops.leaves.fetch_add(1, Ordering::AcqRel);
            },
            || {
                prev_calls.fetch_add(1, Ordering::AcqRel);
            },
            || {
                log_calls.fetch_add(1, Ordering::AcqRel);
            },
        );
        assert_eq!(after_tui, PanicHookAction::ForwardOnly);
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);
        assert_eq!(prev_calls.load(Ordering::Acquire), 2);
        assert_eq!(log_calls.load(Ordering::Acquire), 0);

        let restored_other = Arc::clone(&restored_after);
        let ops_other = ops.clone();
        let prev_other = Arc::clone(&prev_calls);
        let log_other = Arc::clone(&log_calls);
        let after_bg = thread::spawn(move || {
            dispatch_panic_hook(
                tui_tid,
                thread::current().id(),
                &restored_other,
                || {
                    ops_other.leaves.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    prev_other.fetch_add(1, Ordering::AcqRel);
                },
                || {
                    log_other.fetch_add(1, Ordering::AcqRel);
                },
            )
        })
        .join()
        .expect("bg thread");
        assert_eq!(after_bg, PanicHookAction::ForwardOnly);
        assert_eq!(ops.leaves.load(Ordering::Acquire), 1);
        assert_eq!(prev_calls.load(Ordering::Acquire), 3);
        assert_eq!(log_calls.load(Ordering::Acquire), 0);
    }
}
