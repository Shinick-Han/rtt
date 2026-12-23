//! Shared runtime engine gate controlling live captions, translation, and mic attribution
//! (G-3 through G-6, RT-1, RT-2).

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rtt_core::{CaptionLocale, Lang, LanguageSettings, LanguageView, StopToken};
use rtt_pipeline::{SpeakerAttribution, TranslationSwitch};
use rtt_session_core::{
    ActivityMeter, CaptionLocaleState, CaptionLocaleSwitch, CaptureSource, EngineGate,
    MicCaptionMode, MicCaptionsState, MicCaptionsSwitch, SpeakerParams, SttAudioFrame, WorkMode,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};

/// Registry writer used by [`SharedEngineGate`] when captions are turned off (C-L8, C-L3).
pub trait CaptionLocaleStore: Send + Sync {
    /// Persists `locale` into `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`.
    fn write_caption_locale(&self, locale: CaptionLocale) -> Result<(), String>;
}

/// Real Windows Registry writer for [`CaptionLocaleStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32CaptionLocaleStore;

impl CaptionLocaleStore for Win32CaptionLocaleStore {
    fn write_caption_locale(&self, locale: CaptionLocale) -> Result<(), String> {
        let mut hkey = HKEY::default();
        // SAFETY: Creating/opening HKCU subkey with KEY_SET_VALUE.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\LiveCaptions\\UI"),
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW failed: {status:?}"));
        }

        let wide: Vec<u16> = locale
            .tag()
            .encode_utf16()
            .chain(std::iter::once(0u16))
            .collect();
        let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
        // SAFETY: `hkey` is open for KEY_SET_VALUE and `bytes` is a null-terminated UTF-16LE buffer.
        let set_status =
            unsafe { RegSetValueExW(hkey, w!("CaptionLanguage"), Some(0), REG_SZ, Some(&bytes)) };
        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if set_status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed: {set_status:?}"));
        }
        Ok(())
    }
}

struct GateLanguageView {
    locale_switch: Arc<CaptionLocaleSwitch>,
    target_language: Arc<Mutex<Lang>>,
}

impl LanguageView for GateLanguageView {
    fn current(&self) -> LanguageSettings {
        // G-L1: `heard` is `Some(loc.lang())` ONLY when state is `Set(loc)`, `None` otherwise.
        let heard = match self.locale_switch.state() {
            CaptionLocaleState::Set(loc) => Some(loc.lang()),
            CaptionLocaleState::Unknown
            | CaptionLocaleState::Applying { .. }
            | CaptionLocaleState::NeedsRestart { .. }
            | CaptionLocaleState::Failed { .. } => None,
        };
        let target = *self
            .target_language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        LanguageSettings { heard, target }
    }
}

/// Debounce window applied to consecutive caption-gate transitions (G-6).
pub const CAPTION_GATE_DEBOUNCE: Duration = Duration::from_millis(200);

/// User-facing error returned when speaker attribution is requested without a working meter.
pub const METER_UNAVAILABLE_REASON: &str = "Could not open speaker detection meter";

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

/// What the activity meter is currently opened for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum MeterMode {
    #[default]
    Off,
    /// System output only, for speaker diarization while microphone captions are off (M3).
    SystemOnly,
    /// System output and microphone, for microphone captions (RT-1).
    Full,
}

#[derive(Debug, Default)]
struct MeterGateState {
    mode: MeterMode,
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
pub struct SharedEngineGate {
    captions_flag: AtomicBool,
    source_running: AtomicBool,
    captions_state: Mutex<CaptionsGateState>,
    captions_cv: Condvar,
    translation: TranslationSwitch,
    /// [`MicCaptionMode`] as `u8`, read live by the caption source and the pipeline.
    mic_caption_mode: Arc<AtomicU8>,
    soniox_native_translate: Arc<AtomicBool>,
    mic_switch: Arc<MicCaptionsSwitch>,
    locale_switch: Arc<CaptionLocaleSwitch>,
    locale_store: Arc<dyn CaptionLocaleStore>,
    pending_offline_locale: Mutex<Option<CaptionLocale>>,
    target_language: Arc<Mutex<Lang>>,
    translate_me_flag: Arc<AtomicBool>,
    speaker: Option<SpeakerGateBinding>,
    meter_state: Mutex<MeterGateState>,
    diarization_enabled: AtomicBool,
    stt_needs_audio: AtomicBool,
}

impl std::fmt::Debug for SharedEngineGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedEngineGate")
            .field("captions", &self.captions())
            .field("translation", &self.translation())
            .field("mic_caption_mode", &self.mic_caption_mode())
            .field("locale_state", &self.locale_switch.state())
            .field("target_language", &self.target_language())
            .field("translate_me", &self.translate_me())
            .finish_non_exhaustive()
    }
}

impl SharedEngineGate {
    /// Creates a new gate with explicit initial `captions` and `translation` states.
    #[must_use]
    pub fn new(captions: bool, translation: bool) -> Self {
        Self {
            captions_flag: AtomicBool::new(captions),
            source_running: AtomicBool::new(false),
            captions_state: Mutex::new(CaptionsGateState {
                desired: captions,
                last_changed_at: None,
            }),
            captions_cv: Condvar::new(),
            translation: TranslationSwitch::new(translation),
            mic_caption_mode: Arc::new(AtomicU8::new(MicCaptionMode::Off as u8)),
            soniox_native_translate: Arc::new(AtomicBool::new(true)),
            mic_switch: Arc::new(MicCaptionsSwitch::new()),
            locale_switch: Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown)),
            locale_store: Arc::new(Win32CaptionLocaleStore),
            pending_offline_locale: Mutex::new(None),
            target_language: Arc::new(Mutex::new(Lang::Ko)),
            translate_me_flag: Arc::new(AtomicBool::new(false)),
            speaker: None,
            meter_state: Mutex::new(MeterGateState::default()),
            diarization_enabled: AtomicBool::new(false),
            stt_needs_audio: AtomicBool::new(false),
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
        self.translate_me_flag
            .store(params.translate_me, Ordering::Release);
        self.speaker = Some(SpeakerGateBinding { meter, params });
        self
    }

    /// Replaces the [`CaptionLocaleStore`] used when captions are turned off (C-L3, C-L8).
    #[must_use]
    pub fn with_locale_store(mut self, store: Arc<dyn CaptionLocaleStore>) -> Self {
        self.locale_store = store;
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

    /// Returns the shared live `speaker.translate_me` atomic flag for `rtt-pipeline` (LF-M1).
    pub(crate) fn translate_me_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.translate_me_flag)
    }

    /// Returns a live read-only [`LanguageView`] for `rtt-pipeline` (`lang-plan` 3.4, G-L1).
    #[must_use]
    pub fn language_view(&self) -> Arc<dyn LanguageView> {
        Arc::new(GateLanguageView {
            locale_switch: Arc::clone(&self.locale_switch),
            target_language: Arc::clone(&self.target_language),
        })
    }

    /// Records whether a gated caption source thread is currently active in `AssembledRuntime`.
    pub(crate) fn set_source_running(&self, running: bool) {
        self.source_running.store(running, Ordering::Release);
    }

    /// Applies any pending offline caption locale request directly to the registry once captions
    /// are off and no caption source thread is running (C-L8).
    ///
    /// Leaves already-settled states such as `NeedsRestart` or `Failed` untouched unless a new
    /// offline request was queued while stopping or an `Applying` switch was interrupted by stop.
    pub(crate) fn apply_pending_locale_if_offline(&self) {
        if self.stt_needs_audio.load(Ordering::Acquire)
            || self.captions()
            || self.source_running.load(Ordering::Acquire)
        {
            return;
        }
        let queued = self
            .pending_offline_locale
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(to) = queued {
            self.write_offline_locale(to);
            return;
        }
        if let CaptionLocaleState::Applying { to } = self.locale_switch.state() {
            self.write_offline_locale(to);
        }
    }

    fn write_offline_locale(&self, locale: CaptionLocale) {
        match self.locale_store.write_caption_locale(locale) {
            Ok(()) => {
                self.locale_switch
                    .set_state(CaptionLocaleState::Set(locale));
            }
            Err(err) => {
                log::warn!(
                    "failed to write CaptionLanguage registry while captions are off: {err}"
                );
                self.locale_switch.set_state(CaptionLocaleState::Failed {
                    to: locale,
                    reason: format!("Could not write to the registry: {err}"),
                });
            }
        }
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

    /// Enables system-output metering for streaming captions, including when the mic is off.
    pub fn set_stt_needs_audio(&self, on: bool) {
        self.stt_needs_audio.store(on, Ordering::Release);
        self.reconcile_mic_effect();
    }

    /// Subscribes a newly opened caption stream to the activity meter's audio of `source`.
    pub fn subscribe_stt_audio_for(
        &self,
        source: CaptureSource,
    ) -> Option<mpsc::Receiver<SttAudioFrame>> {
        self.speaker.as_ref()?.meter.subscribe_stt_audio_for(source)
    }

    /// Returns the live [`MicCaptionMode`] (as `u8`) shared with caption streams and `rtt-pipeline`.
    #[must_use]
    pub fn mic_caption_mode_arc(&self) -> Arc<AtomicU8> {
        Arc::clone(&self.mic_caption_mode)
    }

    /// Chooses whether Soniox (`true`) or the LLM provider translates captions.
    pub fn set_soniox_native_translate(&self, on: bool) {
        self.soniox_native_translate.store(on, Ordering::Release);
    }

    /// Returns the live `soniox_native_translate` flag shared with the pipeline and Settings.
    #[must_use]
    pub fn soniox_native_translate_arc(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.soniox_native_translate)
    }

    /// Turns speaker diarization metering on or off (M3) and reconciles the meter.
    pub fn set_diarization_enabled(&self, on: bool) {
        self.diarization_enabled.store(on, Ordering::SeqCst);
        self.reconcile_mic_effect();
    }

    /// Reconciles the activity meter and `mic_switch.set_desired(...)` (RT-1, M3): captions with
    /// microphone captions meter both sources; captions with diarization or streaming STT meter system output
    /// only and never open the microphone; anything else stops the meter.
    pub(crate) fn reconcile_mic_effect(&self) {
        let mic = self.mic_captions();
        let streaming = self.stt_needs_audio.load(Ordering::Acquire);
        let want = if self.captions() && mic {
            MeterMode::Full
        } else if self.captions() && (self.diarization_enabled.load(Ordering::SeqCst) || streaming)
        {
            MeterMode::SystemOnly
        } else {
            MeterMode::Off
        };

        let mut guard = self
            .meter_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if !mic {
            guard.start_failed = false;
        }
        if want != MeterMode::Full {
            self.mic_switch.set_desired(false);
        }
        let Some(ref binding) = self.speaker else {
            guard.mode = MeterMode::Off;
            self.mic_switch.set_desired(false);
            return;
        };
        if streaming && guard.mode == MeterMode::Full && want == MeterMode::Full {
            self.mic_switch.set_state(MicCaptionsState::On);
        }
        if guard.mode == want {
            return;
        }
        let result = match want {
            MeterMode::Full => binding.meter.start(),
            MeterMode::SystemOnly => binding.meter.start_system_only(),
            MeterMode::Off => {
                binding.meter.stop();
                Ok(())
            }
        };
        match result {
            Ok(()) => {
                guard.mode = want;
                if want == MeterMode::Full {
                    guard.start_failed = false;
                    self.mic_switch.set_desired(true);
                    if streaming {
                        self.mic_switch.set_state(MicCaptionsState::On);
                    } else if matches!(
                        self.mic_switch.state(),
                        MicCaptionsState::Off | MicCaptionsState::Failed(_)
                    ) {
                        self.mic_switch.set_state(MicCaptionsState::Pending);
                    }
                }
            }
            Err(err) => {
                log::warn!("failed to start activity meter: {err}");
                guard.mode = MeterMode::Off;
                if want == MeterMode::Full {
                    guard.start_failed = true;
                    self.mic_switch.set_desired(false);
                }
            }
        }
    }

    /// Stops microphone captioning and activity metering on runtime shutdown.
    pub(crate) fn shutdown_mic(&self) {
        let mut guard = self
            .meter_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.mic_switch.set_desired(false);
        if guard.mode != MeterMode::Off {
            if let Some(ref binding) = self.speaker {
                binding.meter.stop();
            }
            guard.mode = MeterMode::Off;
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
        self.set_mic_caption_mode(if on {
            MicCaptionMode::Solo
        } else {
            MicCaptionMode::Off
        });
    }

    fn mic_captions(&self) -> bool {
        self.mic_caption_mode() != MicCaptionMode::Off
    }

    fn set_mic_caption_mode(&self, mode: MicCaptionMode) {
        self.mic_caption_mode.store(mode as u8, Ordering::SeqCst);
        self.reconcile_mic_effect();
    }

    fn mic_caption_mode(&self) -> MicCaptionMode {
        MicCaptionMode::from_u8(self.mic_caption_mode.load(Ordering::SeqCst))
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
        if self.stt_needs_audio.load(Ordering::Acquire) {
            return;
        }
        self.locale_switch.request(locale);
        // C-L8: When captions are off and no caption source is active, write registry directly
        // and immediately report Set(locale). If captions were just turned off while the source
        // is still stopping, queue it for `apply_pending_locale_if_offline`.
        if !self.captions() {
            if !self.source_running.load(Ordering::Acquire) {
                *self
                    .pending_offline_locale
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                self.write_offline_locale(locale);
            } else {
                *self
                    .pending_offline_locale
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(locale);
            }
        } else {
            *self
                .pending_offline_locale
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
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

    fn set_translate_me(&self, on: bool) {
        self.translate_me_flag.store(on, Ordering::Release);
    }

    fn translate_me(&self) -> bool {
        self.translate_me_flag.load(Ordering::Acquire)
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
        sys_only_starts: AtomicUsize,
        stops: AtomicUsize,
        running: AtomicBool,
    }

    impl FakeMeter {
        fn new(fail_start: bool) -> Self {
            Self {
                fail_start: AtomicBool::new(fail_start),
                starts: AtomicUsize::new(0),
                sys_only_starts: AtomicUsize::new(0),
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

        fn start_system_only(&self) -> Result<(), AudioError> {
            self.sys_only_starts.fetch_add(1, Ordering::SeqCst);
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

    #[test]
    fn m3_diarization_with_mic_off_meters_system_output_only() {
        let meter = Arc::new(FakeMeter::new(false));
        let gate =
            SharedEngineGate::new(true, true).with_speaker(meter.clone(), SpeakerParams::default());

        gate.set_diarization_enabled(true);
        assert_eq!(meter.sys_only_starts.load(Ordering::SeqCst), 1);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
        assert!(!gate.mic_switch().desired());
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::Off);

        // Mic on opens both sources; mic off goes back to system output only.
        gate.set_mic_captions(true);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 1);
        assert!(gate.mic_switch().desired());
        gate.set_mic_captions(false);
        assert_eq!(meter.sys_only_starts.load(Ordering::SeqCst), 2);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 1);
        assert!(!gate.mic_switch().desired());

        // Captions off stops the meter.
        gate.set_captions(false);
        assert_eq!(meter.stops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn mic_caption_mode_opens_the_microphone_once_for_solo_and_room() {
        let meter = Arc::new(FakeMeter::new(false));
        let gate =
            SharedEngineGate::new(true, true).with_speaker(meter.clone(), SpeakerParams::default());
        gate.set_stt_needs_audio(true);
        let live = gate.mic_caption_mode_arc();

        for (mode, starts, system_only) in [
            (MicCaptionMode::Solo, 1, 1),
            (MicCaptionMode::Room, 1, 1),
            (MicCaptionMode::Solo, 1, 1),
            (MicCaptionMode::Off, 1, 2),
            (MicCaptionMode::Room, 2, 2),
        ] {
            gate.set_mic_caption_mode(mode);
            assert_eq!(gate.mic_caption_mode(), mode);
            assert_eq!(live.load(Ordering::SeqCst), mode as u8);
            assert_eq!(gate.mic_captions(), mode != MicCaptionMode::Off);
            assert_eq!(gate.mic_switch().desired(), mode != MicCaptionMode::Off);
            assert_eq!(meter.starts.load(Ordering::SeqCst), starts, "{mode:?}");
            assert_eq!(
                meter.sys_only_starts.load(Ordering::SeqCst),
                system_only,
                "{mode:?}"
            );
        }

        gate.set_mic_captions(true);
        assert_eq!(gate.mic_caption_mode(), MicCaptionMode::Solo);
        gate.set_mic_captions(false);
        assert_eq!(gate.mic_caption_mode(), MicCaptionMode::Off);
    }

    #[test]
    fn m3_diarization_off_with_mic_off_never_starts_the_meter() {
        let meter = Arc::new(FakeMeter::new(false));
        let gate = SharedEngineGate::new(false, true)
            .with_speaker(meter.clone(), SpeakerParams::default());
        gate.set_diarization_enabled(false);
        gate.set_captions(true);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
        assert_eq!(meter.sys_only_starts.load(Ordering::SeqCst), 0);
        assert!(!gate.mic_switch().desired());
    }

    #[test]
    fn streaming_captions_meter_system_audio_and_leave_live_captions_locale_alone() {
        let meter = Arc::new(FakeMeter::new(false));
        let registry = Arc::new(FakeLocaleStore::new(false));
        let gate = SharedEngineGate::new(true, true)
            .with_speaker(meter.clone(), SpeakerParams::default())
            .with_locale_store(registry.clone());

        gate.set_stt_needs_audio(true);
        assert_eq!(meter.sys_only_starts.load(Ordering::SeqCst), 1);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
        gate.request_caption_locale(CaptionLocale::KoKr);
        gate.set_mic_captions(true);
        assert_eq!(meter.starts.load(Ordering::SeqCst), 1);
        assert_eq!(gate.mic_captions_state(), MicCaptionsState::On);
        gate.set_captions(false);
        gate.request_caption_locale(CaptionLocale::KoKr);
        gate.apply_pending_locale_if_offline();
        assert!(registry.written.lock().unwrap().is_empty());
        assert_eq!(gate.caption_locale_state(), CaptionLocaleState::Unknown);
        assert_eq!(meter.stops.load(Ordering::SeqCst), 1);
    }

    struct FakeLocaleStore {
        written: Mutex<Vec<CaptionLocale>>,
        fail: AtomicBool,
    }

    impl FakeLocaleStore {
        fn new(fail: bool) -> Self {
            Self {
                written: Mutex::new(Vec::new()),
                fail: AtomicBool::new(fail),
            }
        }
    }

    impl CaptionLocaleStore for FakeLocaleStore {
        fn write_caption_locale(&self, locale: CaptionLocale) -> Result<(), String> {
            self.written.lock().unwrap().push(locale);
            if self.fail.load(Ordering::SeqCst) {
                Err("simulated registry failure".to_string())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn g_t1_language_view_returns_heard_only_when_set_and_tracks_target() {
        let gate = SharedEngineGate::new(true, true);
        let view = gate.language_view();
        let sw = gate.locale_switch();

        // Unknown -> heard = None, target = Ko (default).
        assert_eq!(
            view.current(),
            LanguageSettings {
                heard: None,
                target: Lang::Ko,
            }
        );

        // Set(EnUs) -> heard = Some(En).
        sw.set_state(CaptionLocaleState::Set(CaptionLocale::EnUs));
        assert_eq!(
            view.current(),
            LanguageSettings {
                heard: Some(Lang::En),
                target: Lang::Ko,
            }
        );

        // Set(ZhCn) + target changed to Ja -> heard = Some(ZhHans), target = Ja.
        sw.set_state(CaptionLocaleState::Set(CaptionLocale::ZhCn));
        gate.set_target_language(Lang::Ja);
        assert_eq!(
            view.current(),
            LanguageSettings {
                heard: Some(Lang::ZhHans),
                target: Lang::Ja,
            }
        );

        // Applying -> heard = None.
        sw.set_state(CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        });
        assert_eq!(view.current().heard, None);
        assert_eq!(view.current().target, Lang::Ja);

        // NeedsRestart -> heard = None.
        sw.set_state(CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        });
        assert_eq!(view.current().heard, None);

        // Failed -> heard = None.
        sw.set_state(CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "failed".to_string(),
        });
        assert_eq!(view.current().heard, None);

        // Set(KoKr) with target Ko -> same_language() is true.
        sw.set_state(CaptionLocaleState::Set(CaptionLocale::KoKr));
        gate.set_target_language(Lang::Ko);
        assert!(view.current().same_language());
    }

    #[test]
    fn c_t7_offline_caption_locale_request_writes_registry_and_sets_state() {
        let store = Arc::new(FakeLocaleStore::new(false));
        let gate = SharedEngineGate::new(false, false)
            .with_locale_store(Arc::clone(&store) as Arc<dyn CaptionLocaleStore>);
        let view = gate.language_view();

        gate.request_caption_locale(CaptionLocale::KoKr);
        assert_eq!(
            gate.caption_locale_state(),
            CaptionLocaleState::Set(CaptionLocale::KoKr)
        );
        assert_eq!(*store.written.lock().unwrap(), vec![CaptionLocale::KoKr]);
        assert_eq!(view.current().heard, Some(Lang::Ko));

        // Write failure while offline transitions to Failed and clears heard.
        store.fail.store(true, Ordering::SeqCst);
        gate.request_caption_locale(CaptionLocale::JaJp);
        assert!(matches!(
            gate.caption_locale_state(),
            CaptionLocaleState::Failed {
                to: CaptionLocale::JaJp,
                ..
            }
        ));
        assert_eq!(view.current().heard, None);

        // When captions are ON, gate only records desired and does NOT write directly.
        let online_store = Arc::new(FakeLocaleStore::new(false));
        let online_gate = SharedEngineGate::new(true, true)
            .with_locale_store(Arc::clone(&online_store) as Arc<dyn CaptionLocaleStore>);
        online_gate.request_caption_locale(CaptionLocale::KoKr);
        assert!(online_store.written.lock().unwrap().is_empty());
        assert_eq!(
            online_gate.locale_switch().desired(),
            Some(CaptionLocale::KoKr)
        );
        assert_eq!(
            online_gate.caption_locale_state(),
            CaptionLocaleState::Unknown
        );

        // If source stopped while NeedsRestart was already reported, offline flush must NOT overwrite it.
        online_gate
            .locale_switch()
            .set_state(CaptionLocaleState::NeedsRestart {
                to: CaptionLocale::KoKr,
            });
        online_gate.set_captions(false);
        online_gate.set_source_running(false);
        online_gate.apply_pending_locale_if_offline();
        assert!(online_store.written.lock().unwrap().is_empty());
        assert_eq!(
            online_gate.caption_locale_state(),
            CaptionLocaleState::NeedsRestart {
                to: CaptionLocale::KoKr
            }
        );

        // If a request arrives while captions are off but the source thread is still stopping,
        // it queues and flushes once `set_source_running(false)` + `apply_pending_locale_if_offline` runs.
        online_gate.set_source_running(true);
        online_gate.request_caption_locale(CaptionLocale::EnUs);
        assert!(online_store.written.lock().unwrap().is_empty());
        online_gate.set_source_running(false);
        online_gate.apply_pending_locale_if_offline();
        assert_eq!(
            *online_store.written.lock().unwrap(),
            vec![CaptionLocale::EnUs]
        );
        assert_eq!(
            online_gate.caption_locale_state(),
            CaptionLocaleState::Set(CaptionLocale::EnUs)
        );
    }
}
