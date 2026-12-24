//! Headless runtime orchestration for standalone voice dictation (`rtt dictate`,
//! `docs/dictate-plan.md` v5).

use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rtt_audio::WasapiActivityMeter;
use rtt_core::{Clock, Lang, SecretText, StopToken, SystemClock};
use rtt_session_core::{ActivityMeter, CaptureSource, SpeakerParams, SttAudioFrame};
use rtt_store::{StoreError, DEFAULT_USAGE_LOCK_TIMEOUT};
use rtt_stt::audio::usd_micros_for_audio_mode;
use rtt_stt::{transcribe_soniox_utterance_with_updates, DEFAULT_SONIOX_STT_MODEL};
pub use rtt_stt::{DictationError, DictationOptions, DictationResult, DictationUpdate};

use crate::credential::{resolve_soniox_key, SonioxCredentialStore};

/// Dedicated Windows named mutex for `rtt dictate`, separate from the main `rtt` TUI so both
/// can run side by side without interfering.
pub const DICTATE_MUTEX_NAME: &str = "Local\\RTT_Dictate_SingleInstance_v1";

/// Resolves the Soniox API key from Windows Credential Manager or `SONIOX_API_KEY`.
pub fn resolve_dictate_key() -> Result<SecretText, String> {
    resolve_soniox_key(&SonioxCredentialStore).0.ok_or_else(|| {
        "Soniox API key is not set. Save one in `rtt` F1 Settings or set SONIOX_API_KEY."
            .to_string()
    })
}

/// Loads Soniox dictation options (model + `glossary.json` terms) from `<data_dir>`.
///
/// The 50-term protocol cap is applied once inside `SonioxProtocolState::init`.
#[must_use]
pub fn load_dictate_options(data_dir: &Path, translate_to: Option<Lang>) -> DictationOptions {
    let cfg = rtt_store::load_config(data_dir).config;
    let glossary = rtt_store::load_glossary(data_dir).entries;

    let model = if cfg.stt_model.starts_with("stt-rt-") {
        cfg.stt_model
    } else {
        String::new()
    };

    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for entry in glossary {
        let term = entry.term.trim();
        if !term.is_empty() && seen.insert(term.to_ascii_lowercase()) {
            terms.push(term.to_string());
        }
    }

    DictationOptions {
        model,
        terms,
        translate_to: translate_to.map(Lang::soniox_code),
        max_endpoint_delay_ms: None,
    }
}

/// Live capture (default microphone or external PCM) + Soniox streaming utterance with both
/// app-wide and per-utterance cancellation tokens (F1).
pub struct ActiveUtterance {
    /// `None` when the caller supplies the audio.
    meter: Option<WasapiActivityMeter>,
    utterance_stop: StopToken,
    worker: JoinHandle<Result<DictationResult, DictationError>>,
}

/// Stopped capture whose Soniox stream is finalizing on a background worker thread.
pub struct PendingUtterance {
    worker: JoinHandle<Result<DictationResult, DictationError>>,
    capture_error: Option<String>,
}

impl ActiveUtterance {
    /// Opens the default microphone (`MicOnly`) and begins streaming audio to Soniox immediately.
    pub fn start(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<Self, String> {
        Self::start_inner(api_key, options, app_stop, None, None)
    }

    /// Same as [`ActiveUtterance::start`], also returning live transcript updates. The receiver
    /// disconnects once the STT worker exits.
    pub fn start_streaming(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<(Self, mpsc::Receiver<DictationUpdate>), String> {
        let (tx, rx) = mpsc::channel();
        let utterance = Self::start_inner(api_key, options, app_stop, Some(tx), None)?;
        Ok((utterance, rx))
    }

    fn start_inner(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
        updates: Option<mpsc::Sender<DictationUpdate>>,
        cost: Option<WorkerGuard>,
    ) -> Result<Self, String> {
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock));
        let audio_rx = meter
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .ok_or_else(|| "Could not subscribe to microphone audio stream".to_string())?;
        meter
            .start_mic_only()
            .map_err(|err| format!("Could not open default microphone: {err}"))?;

        let utterance_stop = StopToken::new();
        let worker_utterance_stop = utterance_stop.clone();
        let worker = thread::Builder::new()
            .name("rtt-dictate-stt".to_string())
            .spawn(move || {
                record_cost(cost, &options, || {
                    transcribe_soniox_utterance_with_updates(
                        api_key,
                        &options,
                        audio_rx,
                        &app_stop,
                        &worker_utterance_stop,
                        updates,
                    )
                })
            })
            .map_err(|err| {
                meter.stop();
                format!("Could not spawn dictation worker: {err}")
            })?;

        Ok(Self {
            meter: Some(meter),
            utterance_stop,
            worker,
        })
    }

    /// Streams caller-supplied audio to Soniox instead of opening a microphone.
    ///
    /// Dropping the sender of `audio_rx` ends the utterance normally, so drop it before calling
    /// [`ActiveUtterance::stop_capture`]. Stopping `conn_stop` cancels the STT worker, which also
    /// releases [`PendingUtterance::wait`].
    pub fn start_external(
        api_key: SecretText,
        options: DictationOptions,
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
    ) -> Result<Self, String> {
        Self::start_external_inner(api_key, options, audio_rx, conn_stop, None, None)
    }

    /// Same as [`ActiveUtterance::start_external`], also returning live transcript updates. The
    /// receiver disconnects once the STT worker exits.
    pub fn start_external_streaming(
        api_key: SecretText,
        options: DictationOptions,
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
    ) -> Result<(Self, mpsc::Receiver<DictationUpdate>), String> {
        let (tx, rx) = mpsc::channel();
        let utterance =
            Self::start_external_inner(api_key, options, audio_rx, conn_stop, Some(tx), None)?;
        Ok((utterance, rx))
    }

    fn start_external_inner(
        api_key: SecretText,
        options: DictationOptions,
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
        updates: Option<mpsc::Sender<DictationUpdate>>,
        cost: Option<WorkerGuard>,
    ) -> Result<Self, String> {
        Self::start_external_with(move |utterance_stop| {
            record_cost(cost, &options, || {
                transcribe_soniox_utterance_with_updates(
                    api_key,
                    &options,
                    audio_rx,
                    &conn_stop,
                    utterance_stop,
                    updates,
                )
            })
        })
    }

    /// Runs `transcribe` as the STT worker of a meterless utterance. Tests pass an offline worker.
    fn start_external_with(
        transcribe: impl FnOnce(&StopToken) -> Result<DictationResult, DictationError> + Send + 'static,
    ) -> Result<Self, String> {
        let utterance_stop = StopToken::new();
        let worker_utterance_stop = utterance_stop.clone();
        let worker = thread::Builder::new()
            .name("rtt-dictate-stt".to_string())
            .spawn(move || transcribe(&worker_utterance_stop))
            .map_err(|err| format!("Could not spawn dictation worker: {err}"))?;
        Ok(Self {
            meter: None,
            utterance_stop,
            worker,
        })
    }

    /// Returns the token that cancels only this utterance, for use from another thread.
    #[must_use]
    pub fn cancel_token(&self) -> StopToken {
        self.utterance_stop.clone()
    }

    /// Returns `true` if this utterance was cancelled, the microphone failed/dropped frames, or
    /// the STT worker already exited early while recording is still active.
    #[must_use]
    pub fn has_early_failure(&self) -> bool {
        self.utterance_stop.is_stopped()
            || self
                .meter
                .as_ref()
                .is_some_and(WasapiActivityMeter::has_mic_capture_loss)
            || self.worker.is_finished()
    }

    /// Stops microphone capture, drains trailing `< 20ms` audio, reads final capture loss after
    /// joining the meter worker, releases the microphone for the next utterance, and triggers
    /// Soniox EOF by closing the audio channel.
    pub fn stop_capture(self) -> PendingUtterance {
        self.stop_capture_with_error(None)
    }

    /// Same as [`ActiveUtterance::stop_capture`], recording why externally supplied audio is
    /// incomplete. [`PendingUtterance::wait`] then fails with `external_error` instead of returning
    /// the transcript, unless the utterance was cancelled.
    pub fn stop_capture_with_error(self, external_error: Option<String>) -> PendingUtterance {
        self.stop_meter();
        let capture_error = external_error.or_else(|| self.read_capture_error());
        // Dropping `meter` closes `mic_stt_tx`, signaling EOF to `transcribe_soniox_utterance`.
        drop(self.meter);
        PendingUtterance {
            worker: self.worker,
            capture_error,
        }
    }

    /// Cancels only this utterance (without stopping the whole CLI) and returns immediately with
    /// the capture/worker error if already available, avoiding main-loop stalls (F1).
    pub fn abort(self) -> Option<String> {
        self.utterance_stop.stop();
        self.stop_meter();
        let capture_error = self.read_capture_error();
        drop(self.meter);
        if self.worker.is_finished() {
            if let Ok(Err(DictationError::Failed(msg))) = self.worker.join() {
                return capture_error.or(Some(msg));
            }
        }
        capture_error
    }

    /// Aborts this utterance during full CLI shutdown and joins its worker thread.
    pub fn cancel(self) {
        self.utterance_stop.stop();
        self.stop_meter();
        drop(self.meter);
        let _ = self.worker.join();
    }

    fn stop_meter(&self) {
        if let Some(meter) = &self.meter {
            meter.stop();
        }
    }

    fn read_capture_error(&self) -> Option<String> {
        let meter = self.meter.as_ref()?;
        if let Some(err) = meter.take_failure() {
            Some(format!("Microphone capture failed: {err}"))
        } else if meter.has_mic_capture_loss() {
            Some("Microphone frames were dropped during capture".to_string())
        } else {
            None
        }
    }
}

impl PendingUtterance {
    /// Returns `true` once the STT worker has exited, so [`PendingUtterance::wait`] will not block.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    /// Waits for Soniox finalization and enforces that capture loss takes priority over empty
    /// audio (`audio_ms == 0`).
    pub fn wait(self) -> Result<DictationResult, DictationError> {
        let worker_res = match self.worker.join() {
            Ok(res) => res,
            Err(_) => Err(DictationError::Failed(
                "Dictation worker panicked".to_string(),
            )),
        };

        if let Err(DictationError::Cancelled) = &worker_res {
            return Err(DictationError::Cancelled);
        }
        if let Some(err) = self.capture_error {
            return Err(DictationError::Failed(err));
        }
        worker_res
    }
}

/// Wait before retrying a save that found `usage.json.lock` taken.
const LOCK_RETRY_DELAY: Duration = Duration::from_millis(50);
/// How often [`DictateCostRecorder::resolve_today_cost`] checks its stop token.
const STOP_POLL: Duration = Duration::from_millis(10);
const SAVE_TIMED_OUT: &str = "timed out waiting for usage.json save";

/// Returns the estimated charge for one utterance in millionths of a dollar.
#[must_use]
pub fn estimate_dictation_micros(options: &DictationOptions, audio_ms: u64) -> u64 {
    let model = if options.model.is_empty() {
        DEFAULT_SONIOX_STT_MODEL
    } else {
        options.model.as_str()
    };
    usd_micros_for_audio_mode(model, audio_ms, options.translate_to.is_some())
}

/// Returns the current local date as `YYYY-MM-DD`, the key of `usage.json`.
#[must_use]
pub fn current_local_date() -> String {
    rtt_store::local_date_string(SystemClock.now(), rtt_store::local_utc_offset())
}

/// Accumulated cost of one local day, as shown next to a finished utterance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TodayCost {
    /// USD saved in `usage.json` plus what is still waiting to be saved.
    Amount(f64),
    /// The day's cost could not be read or saved, so any amount shown earlier is stale.
    Failed,
    /// Not known yet; keep showing what was shown before.
    Unchanged,
}

/// Adds the estimated cost of finished utterances to `<data_dir>/usage.json`.
///
/// STT workers only add to an in-memory ledger. One background thread saves it and retries, so
/// delivering text never waits for the disk.
pub struct DictateCostRecorder {
    inner: Arc<RecorderInner>,
}

struct RecorderInner {
    data_dir: PathBuf,
    state: Mutex<RecorderState>,
    cvar: Condvar,
}

#[derive(Default)]
struct RecorderState {
    /// STT workers that may still add a cost.
    workers_alive: usize,
    /// Day whose saved cost the writer should read while it is idle.
    seed_day: Option<String>,
    /// Unsaved cost; an amount stays here while it is being saved.
    pending_micros_by_day: BTreeMap<String, u64>,
    /// Days whose save failed, skipped until their next utterance or the final retry on exit.
    deferred_days: HashSet<String>,
    /// Last known content of `usage.json`.
    saved_by_day: BTreeMap<String, f64>,
    failed_days: HashSet<String>,
    shutdown_deadline: Option<Instant>,
    closed: bool,
    /// A save error was already handed out to be shown.
    warned: bool,
    unreported_error: Option<String>,
}

impl RecorderState {
    fn pending_micros(&self, day: &str) -> u64 {
        self.pending_micros_by_day.get(day).copied().unwrap_or(0)
    }

    /// Oldest unsaved day that is not deferred, with its cost.
    fn next_eligible(&self) -> Option<(String, u64)> {
        self.pending_micros_by_day
            .iter()
            .find(|(day, _)| !self.deferred_days.contains(*day))
            .map(|(day, micros)| (day.clone(), *micros))
    }

    fn has_eligible_pending(&self) -> bool {
        self.next_eligible().is_some()
    }

    fn known_cost(&self, day: &str) -> TodayCost {
        if self.failed_days.contains(day) {
            return TodayCost::Failed;
        }
        match self.saved_by_day.get(day) {
            Some(saved) => TodayCost::Amount(saved + micros_to_usd(self.pending_micros(day))),
            None => TodayCost::Unchanged,
        }
    }

    /// Returns `true` if nothing is known about `day`. With an unsaved cost, a value read by
    /// another thread than the writer may already include it.
    fn needs_seed(&self, day: &str) -> bool {
        self.known_cost(day) == TodayCost::Unchanged && self.pending_micros(day) == 0
    }

    fn take_seed_day(&mut self) -> Option<String> {
        if self.shutdown_deadline.is_some() {
            return None;
        }
        let day = self.seed_day.take()?;
        self.needs_seed(&day).then_some(day)
    }

    fn note_error(&mut self, err: String) {
        if !self.warned && self.unreported_error.is_none() {
            self.unreported_error = Some(err);
        }
    }

    fn take_error(&mut self) -> Option<String> {
        let err = self.unreported_error.take();
        self.warned |= err.is_some();
        err
    }
}

fn micros_to_usd(micros: u64) -> f64 {
    micros as f64 / 1_000_000.0
}

/// Returns `true` if `usage.json.lock` stayed taken or the wait for it was cancelled.
fn is_lock_wait_error(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Io { source, .. }
            if matches!(source.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted)
    )
}

impl RecorderInner {
    fn lock(&self) -> MutexGuard<'_, RecorderState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saves pending costs with `save` until the recorder is dropped or its shutdown deadline
    /// passes.
    fn run_writer(&self, save: impl Fn(&Path, &str, f64, Duration) -> Result<f64, StoreError>) {
        let mut state = self.lock();
        while !state.closed {
            let eligible = state.next_eligible();
            if let Some((day, micros)) = eligible {
                let started_in_shutdown = state.shutdown_deadline.is_some();
                let lock_timeout = match state.shutdown_deadline {
                    Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                    None => DEFAULT_USAGE_LOCK_TIMEOUT,
                };
                if lock_timeout.is_zero() {
                    state.note_error(SAVE_TIMED_OUT.to_string());
                    self.cvar.notify_all();
                    return;
                }
                drop(state);
                let saved = save(&self.data_dir, &day, micros_to_usd(micros), lock_timeout);
                state = self.lock();
                match saved {
                    Ok(updated) => {
                        // The day may have gained another utterance during the save.
                        let left = state.pending_micros(&day).saturating_sub(micros);
                        if left == 0 {
                            state.pending_micros_by_day.remove(&day);
                        } else {
                            state.pending_micros_by_day.insert(day.clone(), left);
                        }
                        state.failed_days.remove(&day);
                        state.deferred_days.remove(&day);
                        state.saved_by_day.insert(day, updated);
                        if state.failed_days.is_empty() && !state.warned {
                            state.unreported_error = None;
                        }
                        self.cvar.notify_all();
                    }
                    Err(err) if is_lock_wait_error(&err) => {
                        state = self
                            .cvar
                            .wait_timeout_while(state, LOCK_RETRY_DELAY, |state| {
                                state.shutdown_deadline.is_none() && !state.closed
                            })
                            .unwrap_or_else(PoisonError::into_inner)
                            .0;
                    }
                    Err(err) => {
                        state.note_error(err.to_string());
                        state.saved_by_day.remove(&day);
                        state.failed_days.insert(day.clone());
                        // If shutdown began during this save, the day still gets its final retry.
                        if started_in_shutdown || state.shutdown_deadline.is_none() {
                            state.deferred_days.insert(day);
                            self.cvar.notify_all();
                        }
                    }
                }
                continue;
            }

            let seed_day = state.take_seed_day();
            if let Some(day) = seed_day {
                drop(state);
                let loaded = rtt_store::load_day_cost_strict(&self.data_dir, &day);
                state = self.lock();
                // Only this thread saves, so a cost added meanwhile cannot be in `loaded`.
                if let (Ok(usd), TodayCost::Unchanged) = (loaded, state.known_cost(&day)) {
                    state.saved_by_day.insert(day, usd);
                }
                continue;
            }

            state = self
                .cvar
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl DictateCostRecorder {
    /// Reads today's saved cost and starts the background writer.
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        Self::with_save(data_dir, |data_dir, day, usd, lock_timeout| {
            rtt_store::add_day_cost_within(data_dir, day, usd, lock_timeout, None)
        })
    }

    /// [`DictateCostRecorder::new`] with the disk write replaced; tests control its timing.
    fn with_save(
        data_dir: PathBuf,
        save: impl Fn(&Path, &str, f64, Duration) -> Result<f64, StoreError> + Send + 'static,
    ) -> Arc<Self> {
        let recorder = Arc::new(Self {
            inner: Arc::new(RecorderInner {
                data_dir,
                state: Mutex::default(),
                cvar: Condvar::new(),
            }),
        });
        recorder.seed_day_if_missing(&current_local_date());
        let inner = Arc::clone(&recorder.inner);
        let spawned = thread::Builder::new()
            .name("rtt-dictate-usage".to_string())
            .spawn(move || inner.run_writer(save));
        if let Err(err) = spawned {
            let err = format!("could not start the usage writer: {err}");
            recorder.inner.lock().note_error(err);
        }
        recorder
    }

    /// Same as [`ActiveUtterance::start`], recording the utterance's cost once it is finalized.
    pub fn start_utterance(
        self: &Arc<Self>,
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<ActiveUtterance, String> {
        let cost = Some(self.begin_worker());
        ActiveUtterance::start_inner(api_key, options, app_stop, None, cost)
    }

    /// Same as [`ActiveUtterance::start_streaming`], recording the utterance's cost once it is
    /// finalized.
    pub fn start_streaming_utterance(
        self: &Arc<Self>,
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<(ActiveUtterance, mpsc::Receiver<DictationUpdate>), String> {
        let (tx, rx) = mpsc::channel();
        let cost = Some(self.begin_worker());
        let utterance = ActiveUtterance::start_inner(api_key, options, app_stop, Some(tx), cost)?;
        Ok((utterance, rx))
    }

    /// Same as [`ActiveUtterance::start_external`], recording the utterance's cost once it is
    /// finalized.
    pub fn start_external_utterance(
        self: &Arc<Self>,
        api_key: SecretText,
        options: DictationOptions,
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
    ) -> Result<ActiveUtterance, String> {
        let cost = Some(self.begin_worker());
        ActiveUtterance::start_external_inner(api_key, options, audio_rx, conn_stop, None, cost)
    }

    /// Same as [`ActiveUtterance::start_external_streaming`], recording the utterance's cost once
    /// it is finalized.
    pub fn start_external_streaming_utterance(
        self: &Arc<Self>,
        api_key: SecretText,
        options: DictationOptions,
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
    ) -> Result<(ActiveUtterance, mpsc::Receiver<DictationUpdate>), String> {
        let (tx, rx) = mpsc::channel();
        let cost = Some(self.begin_worker());
        let utterance = ActiveUtterance::start_external_inner(
            api_key,
            options,
            audio_rx,
            conn_stop,
            Some(tx),
            cost,
        )?;
        Ok((utterance, rx))
    }

    /// Registers an STT worker about to be spawned and prepares today's saved cost.
    fn begin_worker(self: &Arc<Self>) -> WorkerGuard {
        self.request_seed_day(current_local_date());
        self.inner.lock().workers_alive += 1;
        WorkerGuard {
            recorder: Arc::clone(self),
        }
    }

    /// Adds `micros` (millionths of a dollar) to `day` and returns without waiting for the save.
    pub fn enqueue(&self, day: String, micros: u64) {
        if micros == 0 {
            return;
        }
        let mut state = self.inner.lock();
        state.deferred_days.remove(&day);
        *state.pending_micros_by_day.entry(day).or_default() += micros;
        self.inner.cvar.notify_all();
    }

    /// Asks the background writer to read the saved cost of `day` unless it is already known.
    pub fn request_seed_day(&self, day: String) {
        let mut state = self.inner.lock();
        if state.needs_seed(&day) {
            state.seed_day = Some(day);
            self.inner.cvar.notify_all();
        }
    }

    /// Requests the new day's saved cost when the local date differs from `last_day`, and updates
    /// `last_day`. Control loops call this on every iteration.
    pub fn check_day_rollover(&self, last_day: &mut String) {
        let today = current_local_date();
        if today != *last_day {
            last_day.clone_from(&today);
            self.request_seed_day(today);
        }
    }

    /// Reads the saved cost of `day` now unless it is already known, waiting at most 200 ms for the
    /// usage lock.
    pub fn seed_day_if_missing(&self, day: &str) {
        if !self.inner.lock().needs_seed(day) {
            return;
        }
        let loaded = rtt_store::load_day_cost_strict(&self.inner.data_dir, day);
        let mut state = self.inner.lock();
        if let (Ok(usd), true) = (loaded, state.needs_seed(day)) {
            state.saved_by_day.insert(day.to_string(), usd);
        }
    }

    /// Returns the cost of `day` from memory without blocking.
    #[must_use]
    pub fn today_cost(&self, day: &str) -> TodayCost {
        self.inner.lock().known_cost(day)
    }

    /// Returns the cost of `day`, waiting up to `wait_limit` for a save in progress or for the
    /// usage lock. Stopping `stop` ends the wait early.
    #[must_use]
    pub fn resolve_today_cost(
        &self,
        day: &str,
        stop: &StopToken,
        wait_limit: Duration,
    ) -> TodayCost {
        let deadline = Instant::now() + wait_limit;
        let remaining = || deadline.saturating_duration_since(Instant::now());

        let mut state = self.inner.lock();
        while state.pending_micros(day) > 0
            && !state.deferred_days.contains(day)
            && !stop.is_stopped()
            && !remaining().is_zero()
        {
            state = self
                .inner
                .cvar
                .wait_timeout(state, remaining().min(STOP_POLL))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if !state.needs_seed(day) {
            return state.known_cost(day);
        }
        drop(state);

        let loaded = rtt_store::load_day_cost_strict_within(
            &self.inner.data_dir,
            day,
            remaining(),
            Some(stop),
        );
        let mut state = self.inner.lock();
        if !state.needs_seed(day) {
            return state.known_cost(day);
        }
        match loaded {
            Ok(usd) => {
                state.saved_by_day.insert(day.to_string(), usd);
                TodayCost::Amount(usd)
            }
            Err(err) if is_lock_wait_error(&err) => TodayCost::Unchanged,
            Err(_) => TodayCost::Failed,
        }
    }

    /// Takes the first save error, once per run. Call this only when the error will be shown.
    pub fn take_unreported_error(&self) -> Option<String> {
        self.inner.lock().take_error()
    }

    /// Retries every unsaved cost once and waits until `deadline` for STT workers and saves to
    /// finish. Returns why a cost was not saved, unless an error was already taken.
    pub fn finish_by(&self, deadline: Instant) -> Option<String> {
        let mut state = self.inner.lock();
        state.shutdown_deadline = Some(deadline);
        state.deferred_days.clear();
        self.inner.cvar.notify_all();
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut state = self
            .inner
            .cvar
            .wait_timeout_while(state, remaining, |state| {
                state.workers_alive > 0 || state.has_eligible_pending()
            })
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        if state.has_eligible_pending() {
            state.note_error(SAVE_TIMED_OUT.to_string());
        }
        state.take_error()
    }
}

impl Drop for DictateCostRecorder {
    fn drop(&mut self) {
        self.inner.lock().closed = true;
        self.inner.cvar.notify_all();
    }
}

/// Counts an STT worker as alive until its cost, if any, is in the ledger.
struct WorkerGuard {
    recorder: Arc<DictateCostRecorder>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.recorder.inner.lock().workers_alive -= 1;
        self.recorder.inner.cvar.notify_all();
    }
}

/// Runs `transcribe` on the STT worker and adds the cost of a finalized utterance to the ledger.
fn record_cost(
    cost: Option<WorkerGuard>,
    options: &DictationOptions,
    transcribe: impl FnOnce() -> Result<DictationResult, DictationError>,
) -> Result<DictationResult, DictationError> {
    let result = transcribe();
    if let (Some(guard), Ok(res)) = (&cost, &result) {
        let micros = estimate_dictation_micros(options, res.audio_ms);
        guard.recorder.enqueue(current_local_date(), micros);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_dictate_options_loads_glossary_ignores_non_soniox_models_and_maps_target_lang() {
        let tmp = std::env::temp_dir().join(format!("rtt_dictate_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(
            tmp.join("config.json"),
            r#"{"stt_model": "gpt-4o-mini-transcribe"}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.join("glossary.json"),
            r#"["rtt-uicommon", "Soniox", "soniox"]"#,
        )
        .unwrap();

        let opts = load_dictate_options(&tmp, Some(Lang::En));
        assert_eq!(opts.model, "");
        assert_eq!(opts.terms, vec!["rtt-uicommon", "Soniox"]);
        assert_eq!(opts.translate_to, Some("en"));
        assert_eq!(opts.max_endpoint_delay_ms, None);

        std::fs::write(tmp.join("config.json"), r#"{"stt_model": "stt-rt-v6"}"#).unwrap();
        let opts2 = load_dictate_options(&tmp, None);
        assert_eq!(opts2.model, "stt-rt-v6");
        assert_eq!(opts2.translate_to, None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pending_utterance_prioritizes_capture_error_over_empty_audio_result() {
        let worker = thread::spawn(|| {
            Ok(DictationResult {
                text: String::new(),
                audio_ms: 0,
            })
        });
        let pending = PendingUtterance {
            worker,
            capture_error: Some("Microphone frames were dropped during capture".to_string()),
        };
        assert!(matches!(pending.wait(), Err(DictationError::Failed(_))));

        // Cancellation still beats capture error during Ctrl+C shutdown.
        let worker_cancel = thread::spawn(|| Err(DictationError::Cancelled));
        let pending_cancel = PendingUtterance {
            worker: worker_cancel,
            capture_error: Some("capture error".to_string()),
        };
        assert_eq!(pending_cancel.wait(), Err(DictationError::Cancelled));
    }

    #[test]
    fn f1_abort_cancels_single_utterance_without_blocking_or_stopping_app() {
        let app_stop = StopToken::new();
        let utterance_stop = StopToken::new();
        let u_clone = utterance_stop.clone();
        let worker = thread::spawn(move || {
            // Simulate a stalled network loop that checks `utterance_stop`.
            while !u_clone.is_stopped() {
                thread::sleep(Duration::from_millis(10));
            }
            Err(DictationError::Cancelled)
        });
        let utterance = ActiveUtterance {
            meter: Some(WasapiActivityMeter::new(
                SpeakerParams::default(),
                Arc::new(SystemClock),
            )),
            utterance_stop: utterance_stop.clone(),
            worker,
        };

        let started = Instant::now();
        let _ = utterance.abort();
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(utterance_stop.is_stopped());
        assert!(!app_stop.is_stopped());

        // Finished STT worker error is returned immediately without blocking.
        let finished_worker =
            thread::spawn(|| Err(DictationError::Failed("auth rejected".to_string())));
        while !finished_worker.is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
        let failed = ActiveUtterance {
            meter: Some(WasapiActivityMeter::new(
                SpeakerParams::default(),
                Arc::new(SystemClock),
            )),
            utterance_stop: StopToken::new(),
            worker: finished_worker,
        };
        assert_eq!(failed.abort(), Some("auth rejected".to_string()));
    }

    #[test]
    fn cancel_token_reports_early_failure_while_worker_is_still_running() {
        let (release, wait_release) = mpsc::channel::<()>();
        let utterance = ActiveUtterance {
            meter: Some(WasapiActivityMeter::new(
                SpeakerParams::default(),
                Arc::new(SystemClock),
            )),
            utterance_stop: StopToken::new(),
            worker: thread::spawn(move || {
                let _ = wait_release.recv();
                Err(DictationError::Cancelled)
            }),
        };
        assert!(!utterance.has_early_failure());
        utterance.cancel_token().stop();
        assert!(!utterance.worker.is_finished());
        assert!(utterance.has_early_failure());
        drop(release);
        utterance.cancel();
    }

    #[test]
    fn pending_utterance_is_finished_once_worker_exits() {
        let (release, wait_release) = mpsc::channel::<()>();
        let pending = PendingUtterance {
            worker: thread::spawn(move || {
                let _ = wait_release.recv();
                Err(DictationError::Cancelled)
            }),
            capture_error: None,
        };
        assert!(!pending.is_finished());
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pending.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(pending.is_finished());
        assert_eq!(pending.wait(), Err(DictationError::Cancelled));
    }

    /// Offline stand-in for the Soniox worker: counts frames until EOF or cancellation.
    fn fake_external(
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        conn_stop: StopToken,
    ) -> ActiveUtterance {
        ActiveUtterance::start_external_with(move |utterance_stop| {
            let mut audio_ms = 0;
            loop {
                if conn_stop.is_stopped() || utterance_stop.is_stopped() {
                    return Err(DictationError::Cancelled);
                }
                match audio_rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(_) => audio_ms += 20,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Ok(DictationResult {
                            text: "done".to_string(),
                            audio_ms,
                        })
                    }
                }
            }
        })
        .unwrap()
    }

    fn frame() -> SttAudioFrame {
        SttAudioFrame {
            at: rtt_core::Timestamp(0),
            samples_16k: [0.0; 320],
            voiced: true,
        }
    }

    #[test]
    fn external_audio_eof_finishes_with_every_frame() {
        let (tx, rx) = mpsc::sync_channel(250);
        let utterance = fake_external(rx, StopToken::new());
        tx.send(frame()).unwrap();
        tx.send(frame()).unwrap();
        assert!(!utterance.has_early_failure());
        drop(tx);
        let result = utterance.stop_capture().wait().unwrap();
        assert_eq!((result.text.as_str(), result.audio_ms), ("done", 40));
    }

    #[test]
    fn external_error_beats_empty_audio_and_a_finished_transcript() {
        for frames in [0, 2] {
            let (tx, rx) = mpsc::sync_channel(250);
            let utterance = fake_external(rx, StopToken::new());
            for _ in 0..frames {
                tx.send(frame()).unwrap();
            }
            drop(tx);
            let pending =
                utterance.stop_capture_with_error(Some("Remote audio backlog exceeded".into()));
            assert_eq!(
                pending.wait(),
                Err(DictationError::Failed(
                    "Remote audio backlog exceeded".into()
                ))
            );
        }
    }

    #[test]
    fn external_abort_cancel_and_conn_stop_end_the_worker_while_audio_is_open() {
        let (_tx, rx) = mpsc::sync_channel(250);
        let conn_stop = StopToken::new();
        let utterance = fake_external(rx, conn_stop.clone());
        let token = utterance.cancel_token();
        assert_eq!(utterance.abort(), None);
        assert!(token.is_stopped());
        assert!(!conn_stop.is_stopped());

        // `cancel` joins the worker, so returning at all proves it stopped.
        let (_tx, rx) = mpsc::sync_channel(250);
        fake_external(rx, StopToken::new()).cancel();

        let (_tx, rx) = mpsc::sync_channel(250);
        let conn_stop = StopToken::new();
        let pending = fake_external(rx, conn_stop.clone()).stop_capture();
        conn_stop.stop();
        assert_eq!(pending.wait(), Err(DictationError::Cancelled));
    }

    // Cost recording

    /// Far from the current date, which every recorder reads on creation.
    const DAY1: &str = "2020-03-01";
    const DAY2: &str = "2020-03-02";
    const LONG: Duration = Duration::from_secs(5);

    fn usage_dir(tag: &str, usage_json: Option<&str>) -> PathBuf {
        let name = format!("rtt_dictate_cost_{tag}_{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(raw) = usage_json {
            std::fs::write(dir.join("usage.json"), raw).unwrap();
        }
        dir
    }

    /// Takes `usage.json.lock` like another RTT process; dropping the file releases it.
    fn hold_usage_lock(dir: &Path) -> std::fs::File {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("usage.json.lock"))
            .unwrap();
        file.lock().unwrap();
        file
    }

    fn saved_usd(dir: &Path, day: &str) -> f64 {
        rtt_store::load_day_cost_strict(dir, day).unwrap()
    }

    fn assert_usd(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    fn assert_amount(cost: TodayCost, expected: f64) {
        match cost {
            TodayCost::Amount(usd) => assert_usd(usd, expected),
            other => panic!("expected {expected}, got {other:?}"),
        }
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + LONG;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn resolve(recorder: &DictateCostRecorder, day: &str, wait_ms: u64) -> TodayCost {
        let wait_limit = Duration::from_millis(wait_ms);
        recorder.resolve_today_cost(day, &StopToken::new(), wait_limit)
    }

    /// `None` saves for real, `Some` fails with that error.
    type Verdict = Option<ErrorKind>;

    struct Gated {
        recorder: Arc<DictateCostRecorder>,
        started_rx: mpsc::Receiver<String>,
        /// Dropping it lets every further save through.
        verdict_tx: mpsc::Sender<Verdict>,
    }

    impl Gated {
        /// A recorder whose every save announces its day and then waits for a verdict.
        fn new(dir: &Path) -> Self {
            let (started_tx, started_rx) = mpsc::channel();
            let (verdict_tx, verdict_rx) = mpsc::channel::<Verdict>();
            let recorder = DictateCostRecorder::with_save(
                dir.to_path_buf(),
                move |dir, day, usd, lock_timeout| {
                    let _ = started_tx.send(day.to_string());
                    match verdict_rx.recv() {
                        Ok(Some(kind)) => Err(StoreError::Io {
                            path: dir.join("usage.json"),
                            source: kind.into(),
                        }),
                        _ => rtt_store::add_day_cost_within(dir, day, usd, lock_timeout, None),
                    }
                },
            );
            Self {
                recorder,
                started_rx,
                verdict_tx,
            }
        }

        fn expect_save_of(&self, day: &str) {
            assert_eq!(self.started_rx.recv_timeout(LONG).unwrap(), day);
        }

        fn answer(&self, verdict: Verdict) {
            self.verdict_tx.send(verdict).unwrap();
        }

        fn is_deferred(&self, day: &str) -> bool {
            self.recorder.inner.lock().deferred_days.contains(day)
        }
    }

    fn offline_utterance(
        recorder: &Arc<DictateCostRecorder>,
        outcome: Result<DictationResult, DictationError>,
    ) -> ActiveUtterance {
        let cost = Some(recorder.begin_worker());
        ActiveUtterance::start_external_with(move |_| {
            record_cost(cost, &DictationOptions::default(), || outcome)
        })
        .unwrap()
    }

    fn spoken(audio_ms: u64) -> Result<DictationResult, DictationError> {
        Ok(DictationResult {
            text: "hello".to_string(),
            audio_ms,
        })
    }

    #[test]
    fn dictation_estimate_uses_the_default_model_and_the_translation_surcharge() {
        const HOUR_MS: u64 = 3_600_000;
        for model in ["", "stt-rt-v6", "stt-rt-custom"] {
            let mut options = DictationOptions {
                model: model.to_string(),
                ..DictationOptions::default()
            };
            assert_eq!(estimate_dictation_micros(&options, HOUR_MS), 120_000);
            options.translate_to = Some("en");
            assert_eq!(estimate_dictation_micros(&options, HOUR_MS), 180_000);
        }
    }

    #[test]
    fn only_finalized_utterances_are_recorded_even_when_nobody_waits_for_them() {
        let dir = usage_dir("finalized", None);
        let recorder = DictateCostRecorder::new(dir.clone());
        drop(offline_utterance(&recorder, spoken(60_000)).stop_capture());
        drop(
            offline_utterance(&recorder, spoken(60_000))
                .stop_capture_with_error(Some("Microphone frames were dropped".to_string())),
        );
        for err in [
            DictationError::Cancelled,
            DictationError::Failed("network".to_string()),
        ] {
            drop(offline_utterance(&recorder, Err(err)).stop_capture());
        }
        assert_eq!(recorder.finish_by(Instant::now() + LONG), None);
        // Summed over all days in case the test runs across midnight.
        let saved = rtt_store::load_usage_strict(&dir).unwrap().days;
        assert_usd(saved.values().sum::<f64>(), 0.004);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_utterance_during_lock_contention_shows_saved_plus_pending_at_once() {
        let today = current_local_date();
        let usage_json = format!("{{\"{today}\": 0.01}}");
        let dir = usage_dir("contention", Some(&usage_json));
        let recorder = DictateCostRecorder::new(dir.clone());
        let lock = hold_usage_lock(&dir);
        let locked_at = Instant::now();
        recorder.enqueue(today.clone(), 100);
        assert_amount(resolve(&recorder, &today, 100), 0.0101);
        assert_amount(recorder.today_cost(&today), 0.0101);
        thread::sleep(Duration::from_millis(250).saturating_sub(locked_at.elapsed()));
        drop(lock);

        wait_until("the cost is saved", || {
            recorder.inner.lock().pending_micros(&today) == 0
        });
        assert_amount(recorder.today_cost(&today), 0.0101);
        assert_usd(saved_usd(&dir, &today), 0.0101);
        assert_eq!(recorder.finish_by(Instant::now() + LONG), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_usage_never_yields_an_amount() {
        let dir = usage_dir("unreadable", Some(""));
        let recorder = DictateCostRecorder::new(dir.clone());
        let today = current_local_date();
        assert_eq!(recorder.today_cost(&today), TodayCost::Unchanged);
        assert_eq!(resolve(&recorder, &today, 100), TodayCost::Failed);

        recorder.enqueue(today.clone(), 100);
        assert_eq!(resolve(&recorder, &today, 5_000), TodayCost::Failed);
        assert_eq!(recorder.today_cost(&today), TodayCost::Failed);
        assert!(recorder.take_unreported_error().is_some());
        assert_eq!(recorder.take_unreported_error(), None);
        // Already reported, so the failed final retry stays quiet.
        assert_eq!(recorder.finish_by(Instant::now() + LONG), None);
        assert_eq!(std::fs::read(dir.join("usage.json")).unwrap(), b"");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn day_rollover_requests_the_new_day_once() {
        let dir = usage_dir("rollover", Some(""));
        let recorder = DictateCostRecorder::new(dir.clone());
        // The broken file kept today unseeded; repair it and pretend midnight just passed.
        std::fs::write(dir.join("usage.json"), "{}").unwrap();
        let mut last_day = DAY1.to_string();
        recorder.check_day_rollover(&mut last_day);
        assert_ne!(last_day, DAY1);
        wait_until("the new day is read", || {
            recorder.today_cost(&last_day) == TodayCost::Amount(0.0)
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utterance_finished_while_the_writer_reads_the_new_day_keeps_the_saved_amount() {
        let dir = usage_dir("midnight", Some(r#"{"2020-03-02": 0.02}"#));
        let gated = Gated::new(&dir);
        let recorder = &gated.recorder;
        let lock = hold_usage_lock(&dir);
        recorder.request_seed_day(DAY2.to_string());
        wait_until("the writer reads the new day", || {
            recorder.inner.lock().seed_day.is_none()
        });
        recorder.enqueue(DAY2.to_string(), 100);
        assert_eq!(recorder.today_cost(DAY2), TodayCost::Unchanged);
        drop(lock);

        // The save itself is still blocked, as it would be under further contention.
        gated.expect_save_of(DAY2);
        assert_amount(resolve(recorder, DAY2, 20), 0.0201);
        gated.answer(None);
        assert_eq!(recorder.finish_by(Instant::now() + LONG), None);
        assert_usd(saved_usd(&dir, DAY2), 0.0201);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_day_with_unsaved_cost_is_never_read_from_disk() {
        let dir = usage_dir(
            "cache_miss",
            Some(r#"{"2020-03-01": 0.01, "2020-03-02": 0.02}"#),
        );
        let gated = Gated::new(&dir);
        let recorder = &gated.recorder;
        recorder.enqueue(DAY1.to_string(), 100);
        gated.expect_save_of(DAY1);
        recorder.seed_day_if_missing(DAY1);
        assert_eq!(resolve(recorder, DAY1, 20), TodayCost::Unchanged);
        // Another day's unsaved cost does not matter.
        assert_amount(resolve(recorder, DAY2, 20), 0.02);

        gated.answer(None);
        wait_until("the first day is saved", || {
            recorder.today_cost(DAY1) != TodayCost::Unchanged
        });
        assert_amount(recorder.today_cost(DAY1), 0.0101);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cost_added_while_another_thread_reads_the_day_is_not_counted_twice() {
        let dir = usage_dir("late_enqueue", Some(r#"{"2020-03-01": 0.01}"#));
        let gated = Gated::new(&dir);
        let lock = hold_usage_lock(&dir);
        thread::scope(|scope| {
            let resolved = scope.spawn(|| resolve(&gated.recorder, DAY1, 1_000));
            thread::sleep(Duration::from_millis(50));
            gated.recorder.enqueue(DAY1.to_string(), 100);
            gated.expect_save_of(DAY1);
            drop(lock);
            assert_eq!(resolved.join().unwrap(), TodayCost::Unchanged);
        });
        gated.answer(None);
        assert_eq!(gated.recorder.finish_by(Instant::now() + LONG), None);
        assert_amount(gated.recorder.today_cost(DAY1), 0.0101);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utterance_added_during_a_save_is_saved_once_by_the_next_one() {
        let dir = usage_dir("mid_save", None);
        let gated = Gated::new(&dir);
        gated.recorder.enqueue(DAY1.to_string(), 100);
        gated.expect_save_of(DAY1);
        gated.recorder.enqueue(DAY1.to_string(), 50);
        gated.answer(None);
        gated.expect_save_of(DAY1);
        assert_usd(saved_usd(&dir, DAY1), 0.0001);
        assert_amount(gated.recorder.today_cost(DAY1), 0.00015);
        gated.answer(None);
        assert_eq!(gated.recorder.finish_by(Instant::now() + LONG), None);
        assert_usd(saved_usd(&dir, DAY1), 0.00015);
        assert!(gated.started_rx.try_recv().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_previous_day_neither_blocks_nor_hides_the_new_day() {
        let dir = usage_dir(
            "bad_day",
            Some(r#"{"2020-03-01": "oops", "2020-03-02": 0.01}"#),
        );
        let recorder = DictateCostRecorder::new(dir.clone());
        recorder.enqueue(DAY1.to_string(), 100);
        recorder.enqueue(DAY2.to_string(), 200);
        assert_amount(resolve(&recorder, DAY2, 5_000), 0.0102);
        assert_eq!(resolve(&recorder, DAY1, 5_000), TodayCost::Failed);
        let err = recorder.finish_by(Instant::now() + LONG).unwrap();
        assert!(err.contains(DAY1), "{err}");
        assert_amount(recorder.today_cost(DAY2), 0.0102);
        assert_usd(saved_usd(&dir, DAY2), 0.0102);
        let raw = std::fs::read_to_string(dir.join("usage.json")).unwrap();
        assert!(raw.contains("oops"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finish_retries_a_failed_day_once_without_a_new_utterance() {
        let dir = usage_dir("recovered", None);
        let gated = Gated::new(&dir);
        gated.recorder.enqueue(DAY1.to_string(), 100);
        gated.expect_save_of(DAY1);
        gated.answer(Some(ErrorKind::PermissionDenied));
        wait_until("the day is deferred", || gated.is_deferred(DAY1));
        assert_eq!(gated.recorder.today_cost(DAY1), TodayCost::Failed);

        gated.answer(None);
        assert_eq!(gated.recorder.finish_by(Instant::now() + LONG), None);
        assert_usd(saved_usd(&dir, DAY1), 0.0001);
        assert_amount(gated.recorder.today_cost(DAY1), 0.0001);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_failing_after_shutdown_began_gets_exactly_one_final_retry() {
        for recovers in [true, false] {
            let dir = usage_dir(&format!("overlap_{recovers}"), None);
            let gated = Gated::new(&dir);
            gated.recorder.enqueue(DAY1.to_string(), 100);
            gated.expect_save_of(DAY1);
            let started = Instant::now();
            let recorder = Arc::clone(&gated.recorder);
            let finish = thread::spawn(move || recorder.finish_by(Instant::now() + LONG));
            wait_until("shutdown begins", || {
                gated.recorder.inner.lock().shutdown_deadline.is_some()
            });
            gated.answer(Some(ErrorKind::PermissionDenied));
            gated.expect_save_of(DAY1);
            gated.answer((!recovers).then_some(ErrorKind::PermissionDenied));

            assert_eq!(finish.join().unwrap().is_none(), recovers);
            assert!(started.elapsed() < LONG, "must not wait for the deadline");
            assert!(gated.started_rx.try_recv().is_err());
            assert_usd(saved_usd(&dir, DAY1), if recovers { 0.0001 } else { 0.0 });
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn previous_day_finishing_late_leaves_the_new_day_intact() {
        let dir = usage_dir(
            "late_day",
            Some(r#"{"2020-03-02": 0.02, "2020-03-03": 0.03}"#),
        );
        let gated = Gated::new(&dir);
        let recorder = &gated.recorder;
        recorder.enqueue(DAY2.to_string(), 100);
        gated.expect_save_of(DAY2);
        gated.answer(None);
        assert_amount(resolve(recorder, DAY2, 5_000), 0.0201);

        recorder.enqueue(DAY1.to_string(), 50);
        gated.expect_save_of(DAY1);
        assert_amount(recorder.today_cost(DAY2), 0.0201);
        gated.answer(Some(ErrorKind::PermissionDenied));
        wait_until("the previous day is deferred", || gated.is_deferred(DAY1));
        assert_eq!(recorder.today_cost(DAY1), TodayCost::Failed);
        assert_amount(recorder.today_cost(DAY2), 0.0201);
        // A day nobody asked about yet comes from the disk.
        assert_eq!(recorder.today_cost("2020-03-03"), TodayCost::Unchanged);
        assert_amount(resolve(recorder, "2020-03-03", 100), 0.03);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_returns_at_the_deadline_while_the_lock_stays_taken() {
        let dir = usage_dir("stalled", None);
        let recorder = DictateCostRecorder::new(dir.clone());
        let lock = hold_usage_lock(&dir);
        let pending = offline_utterance(&recorder, spoken(60_000)).stop_capture();
        let started = Instant::now();
        assert_eq!(pending.wait(), spoken(60_000));
        let err = recorder.finish_by(started + Duration::from_millis(400));
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(err.as_deref(), Some(SAVE_TIMED_OUT));
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropping_the_recorder_ends_its_writer() {
        let dir = usage_dir("dropped", None);
        let recorder = DictateCostRecorder::new(dir.clone());
        let inner = Arc::downgrade(&recorder.inner);
        drop(recorder);
        wait_until("the writer exits", || inner.strong_count() == 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
