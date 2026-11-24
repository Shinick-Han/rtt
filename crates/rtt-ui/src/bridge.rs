//! Non-blocking cross-thread bridge implementing [`UiSink`] (T3.5 / C-RT-4).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{UiSink, UiUpdate};

type WakeFn = Box<dyn Fn() + Send + Sync>;

/// Internal thread-safe queue bridging background threads and the Slint UI event loop.
pub(crate) struct UiBridge {
    queue: Mutex<VecDeque<UiUpdate>>,
    wake: Mutex<Option<WakeFn>>,
    wake_pending: AtomicBool,
}

impl UiBridge {
    /// Creates a new bridge with no wake hook attached yet.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Mutex::new(None),
            wake_pending: AtomicBool::new(false),
        })
    }

    /// Enqueues a [`UiUpdate`] without blocking and schedules at most one pending UI wakeup.
    pub(crate) fn push(&self, update: UiUpdate) {
        if let Ok(mut guard) = self.queue.lock() {
            guard.push_back(update);
        } else {
            log::error!("UI update queue mutex poisoned; dropping update");
            return;
        }
        self.trigger_wake();
    }

    /// Installs the UI-thread wakeup callback and triggers an immediate drain for any updates
    /// queued prior to window creation.
    pub(crate) fn attach_wake(&self, wake: WakeFn) {
        if let Ok(mut guard) = self.wake.lock() {
            *guard = Some(wake);
        }
        let has_pending = self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false);
        if has_pending {
            self.trigger_wake();
        }
    }

    /// Detaches the wakeup callback during shutdown.
    pub(crate) fn detach_wake(&self) {
        if let Ok(mut guard) = self.wake.lock() {
            *guard = None;
        }
        self.wake_pending.store(false, Ordering::Release);
    }

    /// Drains all currently queued updates, clearing the coalesced wakeup flag safely so no
    /// concurrent push can miss a wakeup.
    pub(crate) fn drain(&self) -> Vec<UiUpdate> {
        let mut drained = Vec::new();
        loop {
            self.wake_pending.store(false, Ordering::Release);
            if let Ok(mut guard) = self.queue.lock() {
                drained.extend(guard.drain(..));
            }
            // If another thread pushed between draining and clearing `wake_pending`, loop once more.
            let more = self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false);
            if !more {
                break;
            }
        }
        drained
    }

    fn trigger_wake(&self) {
        let should_wake = self
            .wake_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        if !should_wake {
            return;
        }

        if let Ok(guard) = self.wake.lock() {
            if let Some(wake) = guard.as_ref() {
                wake();
            } else {
                // No window attached yet; clear flag so attach_wake() will flush later.
                self.wake_pending.store(false, Ordering::Release);
            }
        }
    }
}

/// Thread-safe, non-blocking [`UiSink`] implementation for the RTT Slint window.
///
/// Cloning produces another handle targeting the same window. Updates pushed before
/// [`crate::UiApp::run`] begins are buffered and delivered in order once the window starts.
#[derive(Clone)]
pub struct SlintUiSink {
    bridge: Arc<UiBridge>,
}

impl SlintUiSink {
    pub(crate) fn new(bridge: Arc<UiBridge>) -> Self {
        Self { bridge }
    }
}

impl UiSink for SlintUiSink {
    fn send(&self, update: UiUpdate) {
        self.bridge.push(update);
    }
}

impl std::fmt::Debug for SlintUiSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlintUiSink").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    use rtt_core::SourceStatus;

    #[test]
    fn buffers_before_attach_and_coalesces_wakeups() {
        let bridge = UiBridge::new();
        let sink = SlintUiSink::new(bridge.clone());

        sink.send(UiUpdate::Source(SourceStatus::Starting));
        sink.send(UiUpdate::Notice("boot".to_string()));

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = wakes.clone();
        bridge.attach_wake(Box::new(move || {
            wakes_clone.fetch_add(1, Ordering::AcqRel);
        }));

        // Attaching when queue is non-empty triggers one wakeup.
        assert_eq!(wakes.load(Ordering::Acquire), 1);

        // Additional bursts before draining are coalesced into the existing pending wakeup.
        for i in 0..50 {
            sink.send(UiUpdate::Notice(format!("n{i}")));
        }
        assert_eq!(wakes.load(Ordering::Acquire), 1);

        let drained = bridge.drain();
        assert_eq!(drained.len(), 52);

        // Next push after drain triggers a fresh wakeup.
        sink.send(UiUpdate::Source(SourceStatus::Ready));
        assert_eq!(wakes.load(Ordering::Acquire), 2);
        assert_eq!(bridge.drain().len(), 1);
    }

    #[test]
    fn accepts_concurrent_sends_from_multiple_threads() {
        let bridge = UiBridge::new();
        let sink = SlintUiSink::new(bridge.clone());

        let handles: Vec<_> = (0..4)
            .map(|t| {
                let s = sink.clone();
                thread::spawn(move || {
                    for i in 0..100 {
                        s.send(UiUpdate::Notice(format!("t{t}-{i}")));
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().expect("producer thread");
        }

        assert_eq!(bridge.drain().len(), 400);
    }
}
