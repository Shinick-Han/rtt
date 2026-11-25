//! Terminal lifecycle guard, TTY detection, and panic-safe terminal restoration
//! (docs/tui-plan.md 3.6 & 3.7).

use std::io::{self, IsTerminal, Stdout};
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use ratatui::Terminal;

/// Window title applied to the terminal while `rtt-tui` is running (docs/tui-plan.md 3.6).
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

    /// Restores the cursor, leaves the alternate screen, and disables raw mode.
    fn leave(&mut self) -> io::Result<()>;
}

/// Production [`TerminalOps`] backed by `ratatui::crossterm` without mouse capture.
#[derive(Debug, Default)]
pub struct CrosstermOps;

impl CrosstermOps {
    /// Restores stdout from raw mode and alternate screen (safe to call from panic hook).
    pub fn restore_stdout() {
        let mut stdout = io::stdout();
        let _ = execute!(stdout, Show, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

impl TerminalOps for CrosstermOps {
    fn enter(&mut self) -> io::Result<()> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, Hide, SetTitle(TERMINAL_TITLE)) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        Ok(())
    }

    fn leave(&mut self) -> io::Result<()> {
        let mut stdout = io::stdout();
        let exec_res = execute!(stdout, Show, LeaveAlternateScreen);
        let raw_res = disable_raw_mode();
        exec_res.and(raw_res)
    }
}

/// RAII guard guaranteeing terminal restoration on normal exit, error return, or panic unwind.
pub struct TerminalGuard<O: TerminalOps> {
    ops: O,
    restored: Arc<AtomicBool>,
}

impl<O: TerminalOps> TerminalGuard<O> {
    /// Enters terminal mode via `ops` and returns an active [`TerminalGuard`].
    pub fn enter(mut ops: O) -> io::Result<Self> {
        ops.enter()?;
        Ok(Self {
            ops,
            restored: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Returns the shared restoration flag used to coordinate idempotent panic-hook cleanup.
    #[must_use]
    pub fn restored_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.restored)
    }

    /// Restores the terminal explicitly if it has not already been restored.
    pub fn restore(&mut self) -> io::Result<()> {
        if !self.restored.swap(true, Ordering::AcqRel) {
            return self.ops.leave();
        }
        Ok(())
    }
}

impl<O: TerminalOps> Drop for TerminalGuard<O> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Installs a panic hook that invokes `restore_fn` at most once (coordinated via `restored`)
/// before delegating to the previous panic hook.
pub fn install_panic_restore_hook<F>(restored: Arc<AtomicBool>, restore_fn: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let prev = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if !restored.swap(true, Ordering::AcqRel) {
            restore_fn();
        }
        prev(info);
    }));
}

/// Production terminal session combining [`TerminalGuard<CrosstermOps>`], panic hook installation,
/// and the `ratatui::Terminal`.
pub struct LiveTerminal {
    guard: TerminalGuard<CrosstermOps>,
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl LiveTerminal {
    /// Enters raw mode + alternate screen, installs panic restoration hook, and constructs a
    /// `ratatui::Terminal`.
    pub fn enter() -> io::Result<Self> {
        let guard = TerminalGuard::enter(CrosstermOps)?;
        install_panic_restore_hook(guard.restored_flag(), CrosstermOps::restore_stdout);
        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        terminal.clear()?;
        Ok(Self { guard, terminal })
    }

    /// Returns a mutable reference to the underlying `ratatui::Terminal`.
    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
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
    }

    impl MockOps {
        fn new() -> Self {
            Self {
                enters: Arc::new(AtomicUsize::new(0)),
                leaves: Arc::new(AtomicUsize::new(0)),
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
}
