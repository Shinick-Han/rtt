//! Shared runtime engine gate controlling live captions and translation (G-3 through G-6).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use rtt_pipeline::TranslationSwitch;
use rtt_session_core::{EngineGate, MicCaptionsState, WorkMode};

/// Debounce window applied to consecutive caption-gate transitions (G-6).
pub const CAPTION_GATE_DEBOUNCE: Duration = Duration::from_millis(200);

#[derive(Debug)]
struct CaptionsGateState {
    desired: bool,
    last_changed_at: Option<Instant>,
}

/// Decision returned by [`SharedEngineGate::next_caption_action`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateAction {
    /// Start a new caption source instance via the factory.
    Start,
    /// Stop and join the currently running caption source instance.
    Stop,
    /// Exit the caption gate supervisor loop cleanly.
    Shutdown,
}

/// Thread-safe [`EngineGate`] shared between session control and [`crate::assembly::AssembledRuntime`].
///
/// Translation state is delegated directly to a [`TranslationSwitch`] held by `rtt-pipeline`.
/// Caption state wakes the gated caption supervisor with a 200ms trailing debounce (G-6).
#[derive(Debug)]
pub struct SharedEngineGate {
    captions_flag: AtomicBool,
    captions_state: Mutex<CaptionsGateState>,
    captions_cv: Condvar,
    translation: TranslationSwitch,
    mic_captions_flag: AtomicBool,
}

impl SharedEngineGate {
    /// Creates a new gate with explicit initial `captions` and `translation` states.
    #[must_use]
    pub fn new(captions: bool, translation: bool) -> Self {
        Self {
            captions_flag: AtomicBool::new(captions),
            captions_state: Mutex::new(CaptionsGateState {
                desired: captions,
                last_changed_at: None,
            }),
            captions_cv: Condvar::new(),
            translation: TranslationSwitch::new(translation),
            mic_captions_flag: AtomicBool::new(false),
        }
    }

    /// Creates a new gate initialized from a [`WorkMode`].
    #[must_use]
    pub fn from_mode(mode: WorkMode) -> Self {
        Self::new(mode.captions(), mode.translation())
    }

    /// Returns a cloned handle to the underlying [`TranslationSwitch`] for `rtt-pipeline`.
    #[must_use]
    pub fn translation_switch(&self) -> TranslationSwitch {
        self.translation.clone()
    }

    /// Wakes any thread waiting on caption gate transitions (used on runtime shutdown).
    pub(crate) fn wake(&self) {
        if let Ok(_guard) = self.captions_state.lock() {
            self.captions_cv.notify_all();
        }
    }

    /// Blocks until the caption supervisor should start a source, stop the active source,
    /// or shut down, enforcing `debounce` on runtime transitions (G-6).
    pub(crate) fn next_caption_action(
        &self,
        is_active: bool,
        global_stop: &StopToken,
        debounce: Duration,
    ) -> GateAction {
        let Ok(mut guard) = self.captions_state.lock() else {
            return GateAction::Shutdown;
        };

        loop {
            if global_stop.is_stopped() {
                return GateAction::Shutdown;
            }

            if guard.desired == is_active {
                guard = match self.captions_cv.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return GateAction::Shutdown,
                };
                continue;
            }

            match guard.last_changed_at {
                None => {
                    return if guard.desired {
                        GateAction::Start
                    } else {
                        GateAction::Stop
                    };
                }
                Some(changed_at) => {
                    let elapsed = changed_at.elapsed();
                    if elapsed >= debounce {
                        return if guard.desired {
                            GateAction::Start
                        } else {
                            GateAction::Stop
                        };
                    }
                    let remaining = debounce.saturating_sub(elapsed);
                    guard = match self.captions_cv.wait_timeout(guard, remaining) {
                        Ok((g, _)) => g,
                        Err(_) => return GateAction::Shutdown,
                    };
                }
            }
        }
    }
}

impl Default for SharedEngineGate {
    fn default() -> Self {
        Self::from_mode(WorkMode::default())
    }
}

impl EngineGate for SharedEngineGate {
    fn set_captions(&self, on: bool) {
        self.captions_flag.store(on, Ordering::Release);
        if let Ok(mut guard) = self.captions_state.lock() {
            if guard.desired != on {
                guard.desired = on;
                guard.last_changed_at = Some(Instant::now());
                self.captions_cv.notify_all();
            }
        }
    }

    fn set_translation(&self, on: bool) {
        self.translation.set(on);
    }

    fn captions(&self) -> bool {
        self.captions_flag.load(Ordering::Acquire)
    }

    fn translation(&self) -> bool {
        self.translation.is_enabled()
    }

    fn set_mic_captions(&self, on: bool) {
        self.mic_captions_flag.store(on, Ordering::SeqCst);
    }

    fn mic_captions(&self) -> bool {
        self.mic_captions_flag.load(Ordering::SeqCst)
    }

    fn mic_captions_state(&self) -> MicCaptionsState {
        if self.mic_captions() {
            MicCaptionsState::Pending
        } else {
            MicCaptionsState::Off
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn shared_engine_gate_default_and_engine_gate_trait_methods() {
        let gate = Arc::new(SharedEngineGate::default());
        let dyn_gate: Arc<dyn EngineGate> = gate.clone();

        assert!(dyn_gate.captions());
        assert!(dyn_gate.translation());
        assert!(gate.translation_switch().is_enabled());

        dyn_gate.set_translation(false);
        assert!(!dyn_gate.translation());
        assert!(!gate.translation_switch().is_enabled());

        dyn_gate.set_captions(false);
        assert!(!dyn_gate.captions());

        dyn_gate.set_captions(true);
        dyn_gate.set_translation(true);
        assert!(dyn_gate.captions());
        assert!(dyn_gate.translation());
    }
}
