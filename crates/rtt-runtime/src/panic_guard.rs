//! Supervised thread spawning that catches panics and reports them as
//! `log::error!` entries and [`rtt_core::UiUpdate::Notice`] messages (T0.9).

use std::any::Any;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use rtt_core::{UiSink, UiUpdate};

const MAX_PANIC_MESSAGE_CHARS: usize = 200;

/// Completion outcome of a supervised worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadExit {
    /// The worker returned normally.
    Completed,
    /// The worker panicked; the payload was caught, logged, and forwarded as a UI notice.
    Panicked(String),
}

/// Handle to a supervised worker thread spawned via [`spawn_guarded`].
#[derive(Debug)]
pub struct GuardedThread {
    name: String,
    handle: JoinHandle<ThreadExit>,
}

impl GuardedThread {
    /// Returns the worker thread name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits for the worker thread to exit without propagating panics.
    #[must_use]
    pub fn join(self) -> ThreadExit {
        match self.handle.join() {
            Ok(exit) => exit,
            Err(payload) => {
                let msg = extract_panic_message(payload.as_ref());
                log::error!(
                    target: "rtt_app::panic",
                    "thread '{}' aborted unexpectedly: {}",
                    self.name,
                    msg
                );
                ThreadExit::Panicked(msg)
            }
        }
    }
}

/// Spawns a named OS thread whose panics are caught, logged, and sent to `ui_sink` as a
/// [`UiUpdate::Notice`].
pub fn spawn_guarded<F>(
    name: impl Into<String>,
    ui_sink: Arc<dyn UiSink>,
    task: F,
) -> io::Result<GuardedThread>
where
    F: FnOnce() + Send + 'static,
{
    let name = name.into();
    let thread_name = name.clone();
    let handle =
        thread::Builder::new().name(name.clone()).spawn(move || {
            match panic::catch_unwind(AssertUnwindSafe(task)) {
                Ok(()) => ThreadExit::Completed,
                Err(payload) => {
                    let summary = extract_panic_message(payload.as_ref());
                    log::error!(
                        target: "rtt_app::panic",
                        "worker thread '{}' panicked: {}",
                        thread_name,
                        summary
                    );
                    ui_sink.send(UiUpdate::Notice(format!(
                        "Internal error ({thread_name}): {summary}"
                    )));
                    ThreadExit::Panicked(summary)
                }
            }
        })?;

    Ok(GuardedThread { name, handle })
}

/// Extracts a bounded human-readable summary from a panic payload.
#[must_use]
pub fn extract_panic_message(payload: &(dyn Any + Send)) -> String {
    let raw = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    };

    truncate_chars(&raw, MAX_PANIC_MESSAGE_CHARS)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use rtt_testkit::RecordingUiSink;

    use super::*;

    #[test]
    fn panic_injection_is_caught_and_emits_ui_notice() {
        let ui = Arc::new(RecordingUiSink::new());
        let handle = spawn_guarded("injected-worker", ui.clone(), || {
            panic!("injected failure for T0.9");
        })
        .expect("spawn guarded thread");

        let exit = handle.join();
        assert_eq!(
            exit,
            ThreadExit::Panicked("injected failure for T0.9".to_string())
        );

        let notices = ui.notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("injected-worker"));
        assert!(notices[0].contains("injected failure for T0.9"));
    }

    #[test]
    fn normal_worker_completes_without_notices() {
        let ui = Arc::new(RecordingUiSink::new());
        let handle = spawn_guarded("healthy-worker", ui.clone(), || {}).expect("spawn");
        assert_eq!(handle.join(), ThreadExit::Completed);
        assert!(ui.notices().is_empty());
    }
}
