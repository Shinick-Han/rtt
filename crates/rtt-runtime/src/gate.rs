//! Shared runtime engine gate controlling live captions, translation, and mic attribution
//! (G-3 through G-6, RT-1, RT-2).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rtt_core::{CaptionLocale, FixedLanguages, Lang, LanguageSettings, LanguageView, StopToken};
use rtt_pipeline::{SpeakerAttribution, TranslationSwitch};
use rtt_session_core::{
    ActivityMeter, CaptionLocaleState, CaptionLocaleSwitch, EngineGate, MicCaptionsState,
    MicCaptionsSwitch, SpeakerParams, WorkMode,
};

/// Debounce window applied to consecutive caption-gate transitions (G-6).
pub const CAPTION_GATE_DEBOUNCE: Duration = Duration::from_millis(200);

/// User-facing Korean error returned when speaker attribution is requested without a working meter.
pub const METER_UNAVAILABLE_REASON: &str = "화자 구분 계측기를 열 수 없습니다";

#[derive(Debug)]
struct CaptionsGateState {
    desired: bool,
    last_changed_at: Option<Instant>,
}

struct SpeakerGateBinding {
    meter: Arc<dyn ActivityMeter>,
    params: SpeakerParams,
}

impl std::fmt::Debug for SpeakerGateBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpeakerGateBinding")
            .field("params", &self.params)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct MeterGateState {
    effect_active: bool,
    start_failed: bool,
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
/// Microphone captioning and speaker attribution are coordinated via [`MicCaptionsSwitch`] and
/// an optional [`ActivityMeter`] (RT-1).
#[derive(Debug)]
pub struct SharedEngineGate {
    captions_flag: AtomicBool,
    captions_state: Mutex<CaptionsGateState>,
    captions_cv: Condvar,
    translation: TranslationSwitch,
    mic_captions_flag: AtomicBool,
    mic_switch: Arc<MicCaptionsSwitch>,
    locale_switch: Arc<CaptionLocaleSwitch>,
    target_language: Mutex<Lang>,
    speaker: Option<SpeakerGateBinding>,
    meter_state: Mutex<MeterGateState>,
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
            mic_switch: Arc::new(MicCaptionsSwitch::new()),
            locale_switch: Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Set(
                CaptionLocale::EnUs,
            ))),
            target_language: Mutex::new(Lang::Ko),
            speaker: None,
            meter_state: Mutex::new(MeterGateState::default()),
        }
    }

    /// Creates a new gate initialized from a [`WorkMode`].
    #[must_use]
    pub fn from_mode(mode: WorkMode) -> Self {
        Self::new(mode.captions(), mode.translation())
    }

    /// Attaches an [`ActivityMeter`] and [`SpeakerParams`] for microphone speaker attribution (RT-1).
    #[must_use]
    pub fn with_speaker(mut self, meter: Arc<dyn ActivityMeter>, params: SpeakerParams) -> Self {
        self.speaker = Some(SpeakerGateBinding { meter, params });
        self
    }

    /// Returns a cloned handle to the underlying [`TranslationSwitch`] for `rtt-pipeline`.
    #[must_use]
    pub fn translation_switch(&self) -> TranslationSwitch {
        self.translation.clone()
    }

    /// Returns a cloned handle to the shared [`MicCaptionsSwitch`] (RT-1).
    #[must_use]
    pub fn mic_switch(&self) -> Arc<MicCaptionsSwitch> {
        Arc::clone(&self.mic_switch)
    }

    /// Returns a cloned handle to the shared [`CaptionLocaleSwitch`] (`lang-plan` 3.4).
    #[must_use]
    pub fn locale_switch(&self) -> Arc<CaptionLocaleSwitch> {
        Arc::clone(&self.locale_switch)
    }

    /// Returns a read-only [`LanguageView`] for `rtt-pipeline` (`lang-plan` 3.4).
    ///
    /// M0 stub: returns fixed English -> Korean settings until M1 wires live language state.
    #[must_use]
    pub fn language_view(&self) -> Arc<dyn LanguageView> {
        Arc::new(FixedLanguages(LanguageSettings::default()))
    }

    /// Builds [`SpeakerAttribution`] for `rtt-pipeline` when a meter was attached via
    /// [`Self::with_speaker`] (RT-2).
    pub(crate) fn speaker_attribution(&self) -> Option<SpeakerAttribution> {
        let binding = self.speaker.as_ref()?;
        Some(SpeakerAttribution {
            meter: Arc::clone(&binding.meter),
            params: binding.params,
            mic_switch: Arc::clone(&self.mic_switch),
        })
    }

    /// Reconciles `meter.start()`/`stop()` and `mic_switch.set_desired(...)` against the
    /// effective condition `captions() && mic_captions()` (RT-1).
    pub(crate) fn reconcile_mic_effect(&self) {
        let desired_mic = self.mic_captions();
        let desired_captions = self.captions();
        let want_effect = desired_captions && desired_mic;

        let mut guard = self
            .meter_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if !desired_mic {
            guard.start_failed = false;
        }

        if want_effect {
            let Some(ref binding) = self.speaker else {
                guard.effect_active = false;
                self.mic_switch.set_desired(false);
                return;
            };
            if !guard.effect_active {
                match binding.meter.start() {
                    Ok(()) => {
                        guard.effect_active = true;
                        guard.start_failed = false;
                        self.mic_switch.set_desired(true);
                        if matches!(
                            self.mic_switch.state(),
                            MicCaptionsState::Off | MicCaptionsState::Failed(_)
                        ) {
                            self.mic_switch.set_state(MicCaptionsState::Pending);
                        }
                    }
                    Err(err) => {
                        log::warn!("failed to start activity meter: {err}");
                        guard.effect_active = false;
                        guard.start_failed = true;
                        self.mic_switch.set_desired(false);
                    }
                }
            }
        } else if guard.effect_active {
            self.mic_switch.set_desired(false);
            if let Some(ref binding) = self.speaker {
                binding.meter.stop();
            }
            guard.effect_active = false;
        } else {
            self.mic_switch.set_desired(false);
        }
    }

    /// Stops microphone captioning and activity metering on runtime shutdown.
    pub(crate) fn shutdown_mic(&self) {
        let mut guard = self
            .meter_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.mic_switch.set_desired(false);
        if guard.effect_active {
            if let Some(ref binding) = self.speaker {
                binding.meter.stop();
            }
            guard.effect_active = false;
        }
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
        self.reconcile_mic_effect();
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
        self.reconcile_mic_effect();
    }

    fn mic_captions(&self) -> bool {
        self.mic_captions_flag.load(Ordering::SeqCst)
    }

    fn mic_captions_state(&self) -> MicCaptionsState {
        // RT-1 priority order:
        // 1. Request is off -> Off
        if !self.mic_captions() {
            return MicCaptionsState::Off;
        }
        // 2. No meter attached or meter.start() failed -> Failed(METER_UNAVAILABLE_REASON)
        let start_failed = self
            .meter_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .start_failed;
        if self.speaker.is_none() || start_failed {
            return MicCaptionsState::Failed(METER_UNAVAILABLE_REASON.to_string());
        }
        // 3. Captions are off -> Off
        if !self.captions() {
            return MicCaptionsState::Off;
        }
        // 4. Otherwise -> switch.state()
        self.mic_switch.state()
    }

    fn request_caption_locale(&self, locale: CaptionLocale) {
        self.locale_switch.request(locale);
    }

    fn caption_locale_state(&self) -> CaptionLocaleState {
        self.locale_switch.state()
    }

    fn set_target_language(&self, lang: Lang) {
        let mut guard = self
            .target_language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = lang;
    }

    fn target_language(&self) -> Lang {
        *self
            .target_language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use rtt_core::Timestamp;
    use rtt_session_core::{Activity, AudioError, AudioErrorKind, CaptureSource};

    use super::*;

    struct FakeMeter {
        fail_start: AtomicBool,
        starts: AtomicUsize,
        stops: AtomicUsize,
        running: AtomicBool,
    }

    impl FakeMeter {
        fn new(fail_start: bool) -> Self {
            Self {
                fail_start: AtomicBool::new(fail_start),
                starts: AtomicUsize::new(0),
                stops: AtomicUsize::new(0),
                running: AtomicBool::new(false),
            }
        }
    }

    impl ActivityMeter for FakeMeter {
        fn start(&self) -> Result<(), AudioError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            if self.fail_start.load(Ordering::SeqCst) {
                return Err(AudioError::new(AudioErrorKind::NoDevice, "no mic"));
            }
            self.running.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn stop(&self) {
            self.stops.fetch_add(1, Ordering::SeqCst);
            self.running.store(false, Ordering::SeqCst);
        }

        fn is_running(&self, _source: CaptureSource) -> bool {
            self.running.load(Ordering::SeqCst)
        }

        fn activity(&self, _source: CaptureSource, _from: Timestamp, _to: Timestamp) -> Activity {
            Activity::default()
        }

        fn take_failure(&self) -> Option<AudioError> {
            None
        }
    }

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

    #[test]
    fn rt1_mic_captions_state_priority_and_meter_start_stop() {
        // Without meter: off -> Off; on -> Failed(METER_UNAVAILABLE_REASON) even if captions off.
        let no_meter = SharedEngineGate::new(false, true);
        assert_eq!(no_meter.mic_captions_state(), MicCaptionsState::Off);
        no_meter.set_mic_captions(true);
        assert_eq!(
            no_meter.mic_captions_state(),
            MicCaptionsState::Failed(METER_UNAVAILABLE_REASON.to_string())
        );

        // With working meter:
        let meter = Arc::new(FakeMeter::new(false));
        let gate = SharedEngineGate::new(false, true)
            .with_speaker(meter.clone(), SpeakerParams::default());

        // Rule 1: request off -> Off.
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::Off);

        // Rule 3: request on, meter attached, captions off -> Off; meter NOT started yet.
        gate.set_mic_captions(true);
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::Off);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
        assert!(!gate.mic_switch().desired());

        // Turn captions ON -> meter.start() then switch.set_desired(true) -> Pending -> On.
        gate.set_captions(true);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 1);
        assert!(gate.mic_switch().desired());
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::Pending);

        gate.mic_switch().set_state(MicCaptionsState::On);
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::On);

        // Turn captions OFF -> switch.set_desired(false) then meter.stop() -> Rule 3 Off.
        gate.set_captions(false);
        assert!(!gate.mic_switch().desired());
        assert_eq!(meter.stops.load(Ordering::SeqCst), 1);
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::Off);

        // With failing meter: Rule 2 returns Failed(METER_UNAVAILABLE_REASON).
        let failing = Arc::new(FakeMeter::new(true));
        let gate_fail =
            SharedEngineGate::new(true, true).with_speaker(failing, SpeakerParams::default());
        gate_fail.set_mic_captions(true);
        assert!(!gate_fail.mic_switch().desired());
        assert_eq!(
            gate_fail.mic_captions_state(),
            MicCaptionsState::Failed(METER_UNAVAILABLE_REASON.to_string())
        );
    }
}
