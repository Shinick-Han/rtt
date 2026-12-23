//! WASAPI dual-source voice-activity meter implementing `rtt_session_core::ActivityMeter`
//! (`docs/mic-plan.md` 4.2 AU-2).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, Stream, StreamConfig};
use rtt_core::{Clock, Timestamp};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, AudioErrorKind, CaptureSource, SpeakerParams,
    SttAudioFrame,
};

use crate::activity::{ActivityConfig, ActivityFrame, ActivityTimeline, SourceMeterCore};
use crate::convert::{
    convert_frame_f32, convert_frame_f64, convert_frame_i16, convert_frame_i32, convert_frame_u16,
    convert_frame_u8,
};
use crate::pcm_ring::{PcmChunk, SystemPcmRing};
use crate::ring::{audio_ring, AudioRingConsumer, AudioRingProducer};

/// Callback invoked for every analyzed 20ms frame (used by `probes/mic-drill` for `activity.jsonl`).
pub type FrameObserver = Arc<dyn Fn(CaptureSource, ActivityFrame) + Send + Sync>;

struct SourceSlot {
    running: AtomicBool,
    failed: AtomicBool,
    capture_lost: AtomicBool,
    timeline: Mutex<ActivityTimeline>,
    format: Mutex<Option<(u32, u16)>>,
}

impl SourceSlot {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            capture_lost: AtomicBool::new(false),
            timeline: Mutex::new(ActivityTimeline::new()),
            format: Mutex::new(None),
        }
    }
}

struct SharedMeter {
    sys: SourceSlot,
    mic: SourceSlot,
    sys_pcm: Mutex<SystemPcmRing>,
    mic_pcm: Mutex<SystemPcmRing>,
    // Mixed system and microphone audio.
    stt_tx: Mutex<Option<mpsc::SyncSender<SttAudioFrame>>>,
    sys_stt_tx: Mutex<Option<mpsc::SyncSender<SttAudioFrame>>>,
    mic_stt_tx: Mutex<Option<mpsc::SyncSender<SttAudioFrame>>>,
    stop_requested: AtomicBool,
    pending_failure: Mutex<Option<AudioError>>,
    observer: Mutex<Option<FrameObserver>>,
}

impl SharedMeter {
    fn new() -> Self {
        Self {
            sys: SourceSlot::new(),
            mic: SourceSlot::new(),
            sys_pcm: Mutex::new(SystemPcmRing::new()),
            mic_pcm: Mutex::new(SystemPcmRing::new()),
            stt_tx: Mutex::new(None),
            sys_stt_tx: Mutex::new(None),
            mic_stt_tx: Mutex::new(None),
            stop_requested: AtomicBool::new(false),
            pending_failure: Mutex::new(None),
            observer: Mutex::new(None),
        }
    }

    fn slot(&self, source: CaptureSource) -> &SourceSlot {
        match source {
            CaptureSource::SystemOutput => &self.sys,
            CaptureSource::Microphone => &self.mic,
        }
    }

    fn pcm(&self, source: CaptureSource) -> &Mutex<SystemPcmRing> {
        match source {
            CaptureSource::SystemOutput => &self.sys_pcm,
            CaptureSource::Microphone => &self.mic_pcm,
        }
    }

    fn source_stt_tx(
        &self,
        source: CaptureSource,
    ) -> &Mutex<Option<mpsc::SyncSender<SttAudioFrame>>> {
        match source {
            CaptureSource::SystemOutput => &self.sys_stt_tx,
            CaptureSource::Microphone => &self.mic_stt_tx,
        }
    }

    fn record_failure(&self, source: CaptureSource, err: AudioError) {
        let slot = self.slot(source);
        slot.failed.store(true, Ordering::Release);
        slot.running.store(false, Ordering::Release);
        let mut guard = self
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(err);
        }
    }

    fn emit_observer(&self, source: CaptureSource, frame: ActivityFrame) {
        let obs = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(cb) = obs {
            cb(source, frame);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeterMode {
    SystemOnly,
    Full,
    MicOnly,
}

struct MeterRuntime {
    // Dropped before joining worker so cpal callbacks stop cleanly first.
    _sys_stream: Option<Stream>,
    _mic_stream: Option<Stream>,
    worker: Option<JoinHandle<()>>,
    mode: MeterMode,
}

struct OpenedSource {
    stream: Stream,
    consumer: AudioRingConsumer,
    sample_rate: u32,
    channels: u16,
}

/// Independent WASAPI voice-activity meter for system output loopback and microphone (AU-2).
///
/// Opens its own shared-mode capture streams (independent of [`crate::WasapiRecorder`]) and
/// runs a single lightweight background thread computing 20ms mono RMS (dBFS), 10-second
/// 10th-percentile noise floor, voiced flags, and a fixed 120-second binary-searchable timeline.
pub struct WasapiActivityMeter {
    config: ActivityConfig,
    clock: Arc<dyn Clock>,
    shared: Arc<SharedMeter>,
    runtime: Mutex<Option<MeterRuntime>>,
}

impl WasapiActivityMeter {
    /// Creates a stopped [`WasapiActivityMeter`] configured from `params` and `clock`.
    #[must_use]
    pub fn new(params: SpeakerParams, clock: Arc<dyn Clock>) -> Self {
        Self {
            config: ActivityConfig {
                floor_margin_db: params.floor_margin_db,
                abs_floor_db: params.abs_floor_db,
            },
            clock,
            shared: Arc::new(SharedMeter::new()),
            runtime: Mutex::new(None),
        }
    }

    /// Opens the audio sources selected by `mode`. A call in a different mode stops and reopens,
    /// so the microphone is open only while asked for.
    fn start_sources(
        &self,
        mode: MeterMode,
        open: impl FnOnce(&Self, MeterMode) -> Result<MeterRuntime, AudioError>,
    ) -> Result<(), AudioError> {
        let mut rt_guard = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if rt_guard.as_ref().is_some_and(|rt| rt.mode == mode) {
            return Ok(());
        }
        if let Some(rt) = rt_guard.take() {
            self.shutdown(rt);
        }

        self.shared.stop_requested.store(false, Ordering::Release);
        self.shared.sys.failed.store(false, Ordering::Release);
        self.shared.mic.failed.store(false, Ordering::Release);
        self.shared.sys.capture_lost.store(false, Ordering::Release);
        self.shared.mic.capture_lost.store(false, Ordering::Release);
        *self
            .shared
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

        *rt_guard = Some(open(self, mode)?);
        Ok(())
    }

    /// Starts capturing only the default microphone (without opening system output loopback).
    pub fn start_mic_only(&self) -> Result<(), AudioError> {
        self.start_sources(MeterMode::MicOnly, Self::open_sources)
    }

    /// Returns `true` if microphone capture encountered any device failure, `AudioRing` overflow,
    /// or `sync_channel` backpressure drop during the current/last session.
    #[must_use]
    pub fn has_mic_capture_loss(&self) -> bool {
        self.shared.mic.capture_lost.load(Ordering::Acquire)
            || self.shared.mic.failed.load(Ordering::Acquire)
            || self
                .shared
                .pending_failure
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some()
    }

    fn open_sources(&self, mode: MeterMode) -> Result<MeterRuntime, AudioError> {
        let sys_res = matches!(mode, MeterMode::SystemOnly | MeterMode::Full)
            .then(|| open_meter_source(CaptureSource::SystemOutput, Arc::clone(&self.shared)));
        let mic_res = matches!(mode, MeterMode::Full | MeterMode::MicOnly)
            .then(|| open_meter_source(CaptureSource::Microphone, Arc::clone(&self.shared)));

        let (sys_opened, mic_opened) = match (sys_res, mic_res) {
            (Some(Err(e_sys)), None) => return Err(e_sys),
            (None, Some(Err(e_mic))) => return Err(e_mic),
            (Some(Err(e_sys)), Some(Err(e_mic))) => {
                // Neither source opened -> return error (prefer NoDevice if present).
                if e_sys.kind == AudioErrorKind::NoDevice {
                    return Err(e_sys);
                }
                if e_mic.kind == AudioErrorKind::NoDevice {
                    return Err(e_mic);
                }
                return Err(e_sys);
            }
            (s, m) => (s.and_then(Result::ok), m.and_then(Result::ok)),
        };

        let start_ts = self.clock.now();

        let (sys_stream, sys_worker_src) = match sys_opened {
            Some(opened) => {
                if let Err(err) = opened.stream.play() {
                    log::warn!("rtt-audio meter SystemOutput play failed: {err}");
                    (None, None)
                } else {
                    self.shared.sys.running.store(true, Ordering::Release);
                    *self
                        .shared
                        .sys
                        .format
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((opened.sample_rate, opened.channels));
                    (
                        Some(opened.stream),
                        Some((opened.consumer, opened.sample_rate)),
                    )
                }
            }
            None => (None, None),
        };

        let (mic_stream, mic_worker_src) = match mic_opened {
            Some(opened) => {
                if let Err(err) = opened.stream.play() {
                    log::warn!("rtt-audio meter Microphone play failed: {err}");
                    (None, None)
                } else {
                    self.shared.mic.running.store(true, Ordering::Release);
                    *self
                        .shared
                        .mic
                        .format
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((opened.sample_rate, opened.channels));
                    (
                        Some(opened.stream),
                        Some((opened.consumer, opened.sample_rate)),
                    )
                }
            }
            None => (None, None),
        };

        if sys_stream.is_none() && mic_stream.is_none() {
            self.shared.sys.running.store(false, Ordering::Release);
            self.shared.mic.running.store(false, Ordering::Release);
            return Err(AudioError::new(
                AudioErrorKind::Backend,
                "failed to start either activity metering stream",
            ));
        }

        let shared_worker = Arc::clone(&self.shared);
        let clock_worker = Arc::clone(&self.clock);
        let config = self.config;
        let drain_on_stop = mode == MeterMode::MicOnly;
        let worker = thread::Builder::new()
            .name("rtt-audio-meter".to_owned())
            .spawn(move || {
                run_meter_loop(
                    config,
                    clock_worker,
                    start_ts,
                    sys_worker_src,
                    mic_worker_src,
                    drain_on_stop,
                    shared_worker,
                );
            })
            .map_err(|e| {
                self.shared.sys.running.store(false, Ordering::Release);
                self.shared.mic.running.store(false, Ordering::Release);
                AudioError::new(
                    AudioErrorKind::Backend,
                    format!("failed to spawn activity meter thread: {e}"),
                )
            })?;

        Ok(MeterRuntime {
            _sys_stream: sys_stream,
            _mic_stream: mic_stream,
            worker: Some(worker),
            mode,
        })
    }

    fn shutdown(&self, mut rt: MeterRuntime) {
        if rt.mode == MeterMode::MicOnly {
            // Stop CPAL capture first so the worker performs a final drain + tail flush cleanly.
            drop(rt._mic_stream.take());
            self.shared.stop_requested.store(true, Ordering::Release);
            if let Some(handle) = rt.worker.take() {
                let _ = handle.join();
            }
        } else {
            self.shared.stop_requested.store(true, Ordering::Release);
            drop(rt._sys_stream.take());
            drop(rt._mic_stream.take());
            if let Some(handle) = rt.worker.take() {
                let _ = handle.join();
            }
        }
        // A later microphone session must not read this one's audio.
        self.shared
            .mic_pcm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.shared.sys.running.store(false, Ordering::Release);
        self.shared.mic.running.store(false, Ordering::Release);
    }
}

impl ActivityMeter for WasapiActivityMeter {
    fn start(&self) -> Result<(), AudioError> {
        self.start_sources(MeterMode::Full, Self::open_sources)
    }

    fn start_system_only(&self) -> Result<(), AudioError> {
        self.start_sources(MeterMode::SystemOnly, Self::open_sources)
    }

    fn subscribe_stt_audio(&self) -> Option<mpsc::Receiver<SttAudioFrame>> {
        let (tx, rx) = mpsc::sync_channel(STT_CHANNEL_FRAMES);
        *self
            .shared
            .stt_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
        Some(rx)
    }

    fn subscribe_stt_audio_for(
        &self,
        source: CaptureSource,
    ) -> Option<mpsc::Receiver<SttAudioFrame>> {
        let (tx, rx) = mpsc::sync_channel(STT_CHANNEL_FRAMES);
        *self
            .shared
            .source_stt_tx(source)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
        Some(rx)
    }

    fn system_pcm_16k(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32> {
        self.pcm_16k(CaptureSource::SystemOutput, from, to, max_ms)
    }

    fn pcm_16k(
        &self,
        source: CaptureSource,
        from: Timestamp,
        to: Timestamp,
        max_ms: u64,
    ) -> Vec<f32> {
        self.shared
            .pcm(source)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extract_voiced(from, to, max_ms)
    }

    fn stop(&self) {
        let rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(rt) = rt {
            self.shutdown(rt);
        }
    }

    fn is_running(&self, source: CaptureSource) -> bool {
        self.shared.slot(source).running.load(Ordering::Acquire)
    }

    fn activity(&self, source: CaptureSource, from: Timestamp, to: Timestamp) -> Activity {
        let guard = self
            .shared
            .slot(source)
            .timeline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let win = guard.query(from, to);
        Activity {
            voiced_ms: win.voiced_ms,
            covered_ms: win.covered_ms,
        }
    }

    fn take_failure(&self) -> Option<AudioError> {
        self.shared
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl Drop for WasapiActivityMeter {
    fn drop(&mut self) {
        self.stop();
    }
}

// Two seconds of live audio. Bound staging as well as delivery during capture backlogs.
const STT_CHANNEL_FRAMES: usize = 100;
const MAX_UNPAIRED_FRAMES: usize = 5;

#[derive(Default)]
struct SourceBatch {
    activity: Vec<ActivityFrame>,
    stt: VecDeque<PcmChunk>,
}

/// Sends `chunk` unmixed to the subscriber of `source`, dropping it when the channel is full.
fn send_source_stt_frame(source: CaptureSource, chunk: &PcmChunk, shared: &SharedMeter) {
    let mut sender = shared
        .source_stt_tx(source)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(tx) = sender.as_ref() else { return };
    let frame = SttAudioFrame {
        at: chunk.start,
        samples_16k: chunk.samples,
        voiced: chunk.voiced,
    };
    match tx.try_send(frame) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => {
            shared
                .slot(source)
                .capture_lost
                .store(true, Ordering::Release);
        }
        Err(mpsc::TrySendError::Disconnected(_)) => {
            *sender = None;
        }
    }
}

fn send_stt_frames(
    sys: &mut VecDeque<PcmChunk>,
    mic: &mut VecDeque<PcmChunk>,
    both_active: bool,
    last_at: &mut Option<Timestamp>,
    shared: &SharedMeter,
) {
    if sys.is_empty() && mic.is_empty() {
        return;
    }
    let mut sender = shared
        .stt_tx
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while let Some(tx) = sender.as_ref() {
        let next = match (sys.front(), mic.front()) {
            (Some(s), Some(m)) if m.start < s.start => mic.pop_front(),
            (Some(_), Some(_)) => sys.pop_front(),
            (Some(_), None) if !both_active || sys.len() >= MAX_UNPAIRED_FRAMES => sys.pop_front(),
            (None, Some(_)) if !both_active || mic.len() >= MAX_UNPAIRED_FRAMES => mic.pop_front(),
            _ => return,
        };
        let Some(mut chunk) = next else { return };
        // A late counterpart to an interval already sent alone must not be billed twice.
        if last_at.is_some_and(|at| at >= chunk.start) {
            continue;
        }
        if let Some(other) = mic.pop_front_if(|m| m.start == chunk.start) {
            for (sample, other) in chunk.samples.iter_mut().zip(other.samples) {
                *sample = (*sample + other).clamp(-1.0, 1.0);
            }
            chunk.voiced |= other.voiced;
        }
        *last_at = Some(chunk.start);
        let frame = SttAudioFrame {
            at: chunk.start,
            samples_16k: chunk.samples,
            voiced: chunk.voiced,
        };
        if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(frame) {
            *sender = None;
        }
    }
    sys.clear();
    mic.clear();
}

fn run_meter_loop(
    config: ActivityConfig,
    clock: Arc<dyn Clock>,
    start_ts: Timestamp,
    mut sys_src: Option<(AudioRingConsumer, u32)>,
    mut mic_src: Option<(AudioRingConsumer, u32)>,
    drain_on_stop: bool,
    shared: Arc<SharedMeter>,
) {
    let mut sys_core = SourceMeterCore::new(config);
    if let Some((_, rate)) = &sys_src {
        sys_core.start(start_ts, *rate);
    }

    let mut mic_core = SourceMeterCore::new(config);
    if let Some((_, rate)) = &mic_src {
        mic_core.start(start_ts, *rate);
    }

    let mut scratch = vec![0i16; 4096];
    let mut sys_batch = SourceBatch::default();
    let mut mic_batch = SourceBatch::default();
    let mut last_stt_at = None;

    while !shared.stop_requested.load(Ordering::Acquire) {
        let now = clock.now();
        let mut any_active = false;

        if sys_core.is_active() {
            if shared.sys.failed.load(Ordering::Acquire) {
                sys_core.stop();
                sys_src = None;
            } else if let Some((cons, _)) = &mut sys_src {
                any_active = true;
                process_source_tick(
                    CaptureSource::SystemOutput,
                    cons,
                    &mut sys_core,
                    now,
                    &mut scratch,
                    &mut sys_batch,
                    &shared,
                );
            }
        }

        if mic_core.is_active() {
            if shared.mic.failed.load(Ordering::Acquire) {
                mic_core.stop();
                mic_src = None;
            } else if let Some((cons, _)) = &mut mic_src {
                any_active = true;
                process_source_tick(
                    CaptureSource::Microphone,
                    cons,
                    &mut mic_core,
                    now,
                    &mut scratch,
                    &mut mic_batch,
                    &shared,
                );
            }
        }

        send_stt_frames(
            &mut sys_batch.stt,
            &mut mic_batch.stt,
            sys_core.is_active() && mic_core.is_active(),
            &mut last_stt_at,
            &shared,
        );

        if !any_active {
            break;
        }
        thread::sleep(Duration::from_millis(12));
    }

    if drain_on_stop && mic_core.is_active() && !shared.mic.failed.load(Ordering::Acquire) {
        if let Some((cons, _)) = &mut mic_src {
            let now = clock.now();
            process_source_tick_inner(
                CaptureSource::Microphone,
                cons,
                &mut mic_core,
                now,
                &mut scratch,
                &mut mic_batch,
                &shared,
                true,
            );
        }
    }

    sys_core.stop();
    mic_core.stop();
    shared.sys.running.store(false, Ordering::Release);
    shared.mic.running.store(false, Ordering::Release);
}

fn process_source_tick(
    source: CaptureSource,
    consumer: &mut AudioRingConsumer,
    core: &mut SourceMeterCore,
    now: Timestamp,
    scratch: &mut [i16],
    batch: &mut SourceBatch,
    shared: &SharedMeter,
) {
    process_source_tick_inner(source, consumer, core, now, scratch, batch, shared, false);
}

#[allow(clippy::too_many_arguments)]
fn process_source_tick_inner(
    source: CaptureSource,
    consumer: &mut AudioRingConsumer,
    core: &mut SourceMeterCore,
    now: Timestamp,
    scratch: &mut [i16],
    batch: &mut SourceBatch,
    shared: &SharedMeter,
    final_flush: bool,
) {
    batch.activity.clear();
    let stream_stt = !final_flush
        && shared
            .stt_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
    // 1-frame scratch timeline: frames are collected here and pushed under the lock below.
    let mut sink = ActivityTimeline::with_capacity(1);
    let mut on_frame = |frame: ActivityFrame, pcm: Option<&[i16]>| {
        batch.activity.push(frame);
        let chunk = PcmChunk::from_frame(frame, pcm);
        shared
            .pcm(source)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(chunk);
        send_source_stt_frame(source, &chunk, shared);
        if stream_stt {
            if batch.stt.len() == STT_CHANNEL_FRAMES {
                batch.stt.pop_front();
            }
            batch.stt.push_back(chunk);
        }
    };

    // Drain ring buffer outside the timeline mutex so the lock is held for microseconds only.
    let mut got_audio = false;
    loop {
        let popped = consumer.pop_interleaved(scratch);
        if popped == 0 {
            break;
        }
        got_audio = true;
        // Account for dropped frames (if any) via silence padding on the next timestamp step.
        if consumer.take_dropped_frames() > 0 {
            shared
                .slot(source)
                .capture_lost
                .store(true, Ordering::Release);
        }
        core.ingest_frames(&scratch[..popped], now, &mut sink, &mut on_frame);
    }
    if consumer.take_dropped_frames() > 0 {
        shared
            .slot(source)
            .capture_lost
            .store(true, Ordering::Release);
    }

    if final_flush {
        core.flush_tail(&mut sink, &mut on_frame);
    } else if !got_audio {
        core.tick_idle(now, &mut sink, |frame| on_frame(frame, None));
    }

    if !batch.activity.is_empty() {
        {
            let mut tl = shared
                .slot(source)
                .timeline
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for &frame in &batch.activity {
                tl.push(frame);
            }
        }
        for &frame in &batch.activity {
            shared.emit_observer(source, frame);
        }
    }
}

fn open_meter_source(
    source: CaptureSource,
    shared: Arc<SharedMeter>,
) -> Result<OpenedSource, AudioError> {
    let host = cpal::default_host();
    let (device, supported) = match source {
        CaptureSource::SystemOutput => {
            let dev = host.default_output_device().ok_or_else(|| {
                AudioError::new(
                    AudioErrorKind::NoDevice,
                    "no default system output device for activity meter",
                )
            })?;
            let cfg = dev.default_output_config().map_err(map_cpal_err)?;
            (dev, cfg)
        }
        CaptureSource::Microphone => {
            let dev = host.default_input_device().ok_or_else(|| {
                AudioError::new(
                    AudioErrorKind::NoDevice,
                    "no default microphone input device for activity meter",
                )
            })?;
            let cfg = dev.default_input_config().map_err(map_cpal_err)?;
            (dev, cfg)
        }
    };

    let sample_rate = supported.sample_rate();
    let dev_channels = supported.channels().max(1);
    let in_channels = usize::from(dev_channels);
    let sample_format = supported.sample_format();
    let stream_config: StreamConfig = supported.into();

    // 1-second mono lock-free SPSC ring (~96 KiB at 48 kHz).
    let capacity_frames = (sample_rate as usize).max(16_384);
    let (producer, consumer) = audio_ring(capacity_frames, 1);

    let stream = build_mono_meter_stream(
        &device,
        stream_config,
        sample_format,
        in_channels,
        producer,
        source,
        shared,
    )?;

    Ok(OpenedSource {
        stream,
        consumer,
        sample_rate,
        channels: dev_channels,
    })
}

fn handle_stream_error(shared: &SharedMeter, source: CaptureSource, err: cpal::Error) {
    if err.kind() == cpal::ErrorKind::Xrun {
        // Keep meeting streams alive on WASAPI discontinuity, but flag loss for MicOnly dictation (F3).
        shared
            .slot(source)
            .capture_lost
            .store(true, Ordering::Release);
        return;
    }
    log::warn!("rtt-audio activity meter {source:?} stream error: {err}");
    shared.record_failure(source, map_cpal_err(err));
}

fn build_mono_meter_stream(
    device: &cpal::Device,
    stream_config: StreamConfig,
    sample_format: SampleFormat,
    in_channels: usize,
    mut producer: AudioRingProducer,
    source: CaptureSource,
    shared: Arc<SharedMeter>,
) -> Result<Stream, AudioError> {
    let err_callback = move |err: cpal::Error| handle_stream_error(&shared, source, err);

    let res = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_f32(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_i16(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            stream_config,
            move |data: &[i32], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_i32(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I24 => device.build_input_stream(
            stream_config,
            move |data: &[cpal::I24], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let mut sum = 0i64;
                    for &s in frame {
                        sum += i64::from(s.to_sample::<i16>());
                    }
                    out[0] = (sum / (frame.len() as i64))
                        .clamp(i64::from(i16::MIN), i64::from(i16::MAX))
                        as i16;
                    producer.push_one_frame(&out[..1]);
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            stream_config,
            move |data: &[u16], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_u16(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::F64 => device.build_input_stream(
            stream_config,
            move |data: &[f64], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_f64(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U8 => device.build_input_stream(
            stream_config,
            move |data: &[u8], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_u8(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        other => {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                format!("unsupported meter sample format: {other:?}"),
            ));
        }
    };

    res.map_err(map_cpal_err)
}

fn map_cpal_err(err: cpal::Error) -> AudioError {
    let kind = match err.kind() {
        cpal::ErrorKind::DeviceNotAvailable => AudioErrorKind::NoDevice,
        cpal::ErrorKind::UnsupportedConfig | cpal::ErrorKind::UnsupportedOperation => {
            AudioErrorKind::Unsupported
        }
        cpal::ErrorKind::DeviceBusy => AudioErrorKind::Busy,
        _ => AudioErrorKind::Backend,
    };
    AudioError::new(kind, format!("activity meter backend error: {err}"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;

    use rtt_core::SystemClock;

    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    struct FakeUtcClock(AtomicI64);

    impl FakeUtcClock {
        fn new(start_ms: i64) -> Self {
            Self(AtomicI64::new(start_ms))
        }

        fn advance(&self, delta_ms: i64) {
            self.0.fetch_add(delta_ms, Ordering::SeqCst);
        }
    }

    impl Clock for FakeUtcClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn au2_wasapi_activity_meter_is_send_sync_and_idempotent_when_stopped() {
        assert_send_sync::<WasapiActivityMeter>();
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock));
        assert!(!meter.is_running(CaptureSource::SystemOutput));
        assert!(!meter.is_running(CaptureSource::Microphone));
        assert!(meter.take_failure().is_none());
        // Stop while already stopped is idempotent.
        meter.stop();
        meter.stop();
        let act = meter.activity(
            CaptureSource::SystemOutput,
            Timestamp::from_millis(0),
            Timestamp::from_millis(1000),
        );
        assert_eq!(act, Activity::default());
    }

    #[test]
    fn au2_single_source_failure_stops_only_that_source_and_reports_once() {
        let clock = Arc::new(FakeUtcClock::new(10_000));
        let shared = Arc::new(SharedMeter::new());
        shared.sys.running.store(true, Ordering::Release);
        shared.mic.running.store(true, Ordering::Release);

        let (mut sys_prod, sys_cons) = audio_ring(48_000, 1);
        let (mut mic_prod, mic_cons) = audio_ring(48_000, 1);

        let shared_worker = Arc::clone(&shared);
        let clock_worker: Arc<dyn Clock> = clock.clone();
        let handle = thread::spawn(move || {
            run_meter_loop(
                ActivityConfig::default(),
                clock_worker,
                Timestamp::from_millis(10_000),
                Some((sys_cons, 48_000)),
                Some((mic_cons, 48_000)),
                false,
                shared_worker,
            );
        });

        // Push 200ms of audio on both sources.
        let tone = vec![8_000i16; 960]; // 20ms @ 48kHz
        for _ in 0..10 {
            clock.advance(20);
            sys_prod.push_interleaved(&tone);
            mic_prod.push_interleaved(&tone);
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(30));

        // Simulate microphone disconnect ONLY.
        shared.record_failure(
            CaptureSource::Microphone,
            AudioError::new(AudioErrorKind::NoDevice, "mic unplugged"),
        );

        assert!(!shared.mic.running.load(Ordering::Acquire));
        assert!(shared.sys.running.load(Ordering::Acquire));

        // Continue advancing 200ms on SystemOutput only.
        for _ in 0..10 {
            clock.advance(20);
            sys_prod.push_interleaved(&tone);
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(30));

        shared.stop_requested.store(true, Ordering::Release);
        let _ = handle.join();

        // SystemOutput kept covering [10_200, 10_400) while Microphone stopped at 10_200.
        let sys_after = shared.sys.timeline.lock().expect("sys lock").query(
            Timestamp::from_millis(10_200),
            Timestamp::from_millis(10_400),
        );
        let mic_after = shared.mic.timeline.lock().expect("mic lock").query(
            Timestamp::from_millis(10_200),
            Timestamp::from_millis(10_400),
        );

        assert!(
            sys_after.covered_ms >= 160,
            "SystemOutput must continue after Microphone fails: {:?}",
            sys_after
        );
        assert_eq!(
            mic_after.covered_ms, 0,
            "Failed Microphone must stop accumulating covered_ms: {:?}",
            mic_after
        );

        let err = shared
            .pending_failure
            .lock()
            .expect("err lock")
            .take()
            .expect("failure reported once");
        assert_eq!(err.kind, AudioErrorKind::NoDevice);
        assert!(
            shared
                .pending_failure
                .lock()
                .expect("err lock")
                .take()
                .is_none(),
            "second take_failure must be None"
        );
    }

    #[test]
    fn stt_flushes_skew_drops_late_and_full_frames_and_releases_closed_channel() {
        let shared = SharedMeter::new();
        let (tx, rx) = mpsc::sync_channel(1);
        *shared.stt_tx.lock().unwrap() = Some(tx);
        let chunk = |i: i64| PcmChunk {
            start: Timestamp::from_millis(20 * i),
            samples: [0.25; 320],
            voiced: true,
        };
        let mut sys = (0..5).map(chunk).collect();
        let mut mic = VecDeque::new();
        let mut last = None;
        send_stt_frames(&mut sys, &mut mic, true, &mut last, &shared);
        assert_eq!(sys.len(), 4);
        assert_eq!(rx.try_recv().unwrap().samples_16k, [0.25; 320]);

        // Late mic frame 0 is skipped, frame 1 is mixed, and frames 2..4 hit a full channel.
        mic.extend((0..5).map(chunk));
        send_stt_frames(&mut sys, &mut mic, true, &mut last, &shared);
        let mixed = rx.try_recv().unwrap();
        assert_eq!(mixed.at, chunk(1).start);
        assert_eq!(mixed.samples_16k, [0.5; 320]);
        assert_eq!(last, Some(chunk(4).start));
        assert!(mic.is_empty() && sys.is_empty());

        drop(rx);
        mic.extend((5..10).map(chunk));
        send_stt_frames(&mut sys, &mut mic, true, &mut last, &shared);
        assert!(shared.stt_tx.lock().unwrap().is_none());
        assert!(mic.is_empty());
    }

    // Feed the real meter worker through synthetic device rings, using the normal mode switch.
    fn open_stt_test_sources(
        meter: &WasapiActivityMeter,
        mode: MeterMode,
    ) -> Result<MeterRuntime, AudioError> {
        let source = |mic| {
            let (mut producer, consumer) = audio_ring(48_000, 1);
            for i in 0..50 {
                let sample = match (mic, i) {
                    (true, 3) => 8192,
                    (_, 0..10) => 0,
                    (false, _) => 16_384,
                    (true, 10) => 24_576,
                    (true, _) => 8192,
                };
                producer.push_interleaved(&[sample; 960]);
            }
            (consumer, 48_000)
        };
        let sys = matches!(mode, MeterMode::SystemOnly | MeterMode::Full).then(|| source(false));
        let mic = matches!(mode, MeterMode::Full | MeterMode::MicOnly).then(|| source(true));
        let shared = meter.shared.clone();
        let clock = meter.clock.clone();
        let start = clock.now();
        let config = meter.config;
        let worker = thread::spawn(move || {
            run_meter_loop(
                config,
                clock,
                start,
                sys,
                mic,
                mode == MeterMode::MicOnly,
                shared,
            )
        });
        Ok(MeterRuntime {
            _sys_stream: None,
            _mic_stream: None,
            worker: Some(worker),
            mode,
        })
    }

    #[test]
    fn stt_receiver_survives_mode_switches_and_only_stt_hears_the_microphone() {
        let clock = Arc::new(FakeUtcClock::new(0));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        let rx = meter.subscribe_stt_audio().unwrap();
        for (run, full) in [false, true, false].into_iter().enumerate() {
            let start = Timestamp::from_millis(run as i64 * 1000);
            let mode = if full {
                MeterMode::Full
            } else {
                MeterMode::SystemOnly
            };
            meter
                .start_sources(mode, |meter, mode| {
                    if run != 0 {
                        clock.advance(1000);
                    }
                    open_stt_test_sources(meter, mode)
                })
                .unwrap();
            for i in 0..50 {
                let frame = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                assert_eq!(frame.at, start.add_ms(20 * i));
                let sample = match (full, i) {
                    (true, 3) => 0.25,
                    (_, 0..10) => 0.0,
                    (false, _) => 0.5,
                    (true, 10) => 1.0,
                    (true, _) => 0.75,
                };
                assert_eq!(frame.samples_16k, [sample; 320]);
                assert_eq!(frame.voiced, sample != 0.0);
            }
            let pcm = meter.system_pcm_16k(start.add_ms(200), start.add_ms(1000), 800);
            assert_eq!(pcm, vec![0.5; 40 * 320]);
        }
    }

    #[test]
    fn mic_only_mode_streams_only_microphone_frames() {
        let clock = Arc::new(FakeUtcClock::new(0));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        let sys_rx = meter
            .subscribe_stt_audio_for(CaptureSource::SystemOutput)
            .unwrap();
        let mic_rx = meter
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .unwrap();
        meter
            .start_sources(MeterMode::MicOnly, open_stt_test_sources)
            .unwrap();
        for i in 0..50 {
            let frame = mic_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(frame.at, Timestamp::from_millis(20 * i));
            let sample = match i {
                3 => 0.25,
                0..10 => 0.0,
                10 => 0.75,
                _ => 0.25,
            };
            assert_eq!(frame.samples_16k, [sample; 320]);
        }
        assert!(sys_rx.try_recv().is_err());
        assert!(!meter.has_mic_capture_loss());
        meter.stop();
    }

    #[test]
    fn mic_only_stop_flushes_sub_20ms_tail_and_reports_ring_and_channel_loss() {
        // 1. Sub-20ms trailing tail (e.g. 10ms = 480 samples at 48 kHz) is zero-padded and emitted on stop.
        let clock = Arc::new(FakeUtcClock::new(0));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        let mic_rx = meter
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .unwrap();
        meter
            .start_sources(MeterMode::MicOnly, |meter, mode| {
                let (mut producer, consumer) = audio_ring(48_000, 1);
                // 1 full 20ms frame (960 samples) + 10ms tail (480 samples).
                producer.push_interleaved(&[16_384; 960]);
                producer.push_interleaved(&[8_192; 480]);
                let shared = meter.shared.clone();
                let clock = meter.clock.clone();
                let start = clock.now();
                let config = meter.config;
                let worker = thread::spawn(move || {
                    run_meter_loop(
                        config,
                        clock,
                        start,
                        None,
                        Some((consumer, 48_000)),
                        true,
                        shared,
                    )
                });
                Ok(MeterRuntime {
                    _sys_stream: None,
                    _mic_stream: None,
                    worker: Some(worker),
                    mode,
                })
            })
            .unwrap();
        let first = mic_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.samples_16k, [0.5; 320]);
        meter.stop();
        let tail = mic_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // First half (160 samples = 10ms) has 0.25, second half zero-padded to 0.0.
        assert_eq!(&tail.samples_16k[..160], &[0.25; 160]);
        assert_eq!(&tail.samples_16k[160..], &[0.0; 160]);
        assert!(!meter.has_mic_capture_loss());

        // 2. AudioRing overflow sets capture_lost.
        let meter2 = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        let _rx2 = meter2
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .unwrap();
        meter2
            .start_sources(MeterMode::MicOnly, |meter, mode| {
                let (mut producer, consumer) = audio_ring(960, 1);
                // Push 2 frames into a 1-frame ring -> guaranteed ring overflow.
                producer.push_interleaved(&[8_192; 960]);
                producer.push_interleaved(&[8_192; 960]);
                let shared = meter.shared.clone();
                let clock = meter.clock.clone();
                let start = clock.now();
                let config = meter.config;
                let worker = thread::spawn(move || {
                    run_meter_loop(
                        config,
                        clock,
                        start,
                        None,
                        Some((consumer, 48_000)),
                        true,
                        shared,
                    )
                });
                Ok(MeterRuntime {
                    _sys_stream: None,
                    _mic_stream: None,
                    worker: Some(worker),
                    mode,
                })
            })
            .unwrap();
        meter2.stop();
        assert!(meter2.has_mic_capture_loss());

        // 3. Full sync_channel sets capture_lost.
        let meter3 = WasapiActivityMeter::new(SpeakerParams::default(), clock);
        let _unread_rx = meter3
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .unwrap();
        meter3
            .start_sources(MeterMode::MicOnly, |meter, mode| {
                let (mut producer, consumer) = audio_ring(48_000 * 4, 1);
                // 120 frames > STT_CHANNEL_FRAMES (100) with unread receiver -> channel Full.
                for _ in 0..120 {
                    producer.push_interleaved(&[8_192; 960]);
                }
                let shared = meter.shared.clone();
                let clock = meter.clock.clone();
                let start = clock.now();
                let config = meter.config;
                let worker = thread::spawn(move || {
                    run_meter_loop(
                        config,
                        clock,
                        start,
                        None,
                        Some((consumer, 48_000)),
                        true,
                        shared,
                    )
                });
                Ok(MeterRuntime {
                    _sys_stream: None,
                    _mic_stream: None,
                    worker: Some(worker),
                    mode,
                })
            })
            .unwrap();
        meter3.stop();
        assert!(meter3.has_mic_capture_loss());
    }

    #[test]
    fn m5_source_channels_stay_separate_and_mic_pcm_ends_with_its_session() {
        const SYS: CaptureSource = CaptureSource::SystemOutput;
        const MIC: CaptureSource = CaptureSource::Microphone;
        let clock = Arc::new(FakeUtcClock::new(0));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        let sys_rx = meter.subscribe_stt_audio_for(SYS).unwrap();
        let mic_rx = meter.subscribe_stt_audio_for(MIC).unwrap();
        let from = |run: i64| Timestamp::from_millis(run * 1000);
        let switch = |run: i64, full: bool| {
            let mode = if full {
                MeterMode::Full
            } else {
                MeterMode::SystemOnly
            };
            meter
                .start_sources(mode, |meter, mode| {
                    if run != 0 {
                        clock.advance(1000);
                    }
                    open_stt_test_sources(meter, mode)
                })
                .unwrap();
        };
        let expect_frames = |rx: &mpsc::Receiver<SttAudioFrame>, run, sample: fn(i64) -> f32| {
            for i in 0..50 {
                let frame = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                assert_eq!(frame.at, from(run).add_ms(20 * i));
                assert_eq!(frame.samples_16k, [sample(i); 320]);
                assert_eq!(frame.voiced, sample(i) != 0.0);
            }
        };
        let sys_sample = |i| if i < 10 { 0.0 } else { 0.5 };
        let mic_sample = |i| match i {
            3 => 0.25,
            0..10 => 0.0,
            10 => 0.75,
            _ => 0.25,
        };
        let mic_pcm = |run| meter.pcm_16k(MIC, from(run).add_ms(200), from(run + 1), 800);

        // The same system receiver keeps working through SystemOnly -> Full -> SystemOnly.
        switch(0, false);
        expect_frames(&sys_rx, 0, sys_sample);
        assert!(mic_rx.try_recv().is_err());

        switch(1, true);
        expect_frames(&sys_rx, 1, sys_sample);
        expect_frames(&mic_rx, 1, mic_sample);
        let mut expected = vec![0.75; 320];
        expected.resize(40 * 320, 0.25);
        assert_eq!(mic_pcm(1), expected);
        assert_eq!(
            meter.pcm_16k(SYS, from(1).add_ms(200), from(2), 800),
            vec![0.5; 40 * 320]
        );

        switch(2, false);
        assert!(mic_pcm(1).is_empty());
        expect_frames(&sys_rx, 2, sys_sample);
        assert!(mic_rx.try_recv().is_err());

        switch(3, true);
        expect_frames(&mic_rx, 3, mic_sample);
        assert_eq!(mic_pcm(3), expected);
        meter.stop();
        assert!(mic_pcm(3).is_empty());
        expect_frames(&sys_rx, 3, sys_sample);

        // A dropped microphone receiver frees its slot and leaves the system stream alone.
        drop(mic_rx);
        switch(4, true);
        expect_frames(&sys_rx, 4, sys_sample);
        meter.stop();
        assert!(meter.shared.mic_stt_tx.lock().unwrap().is_none());
        assert!(meter.shared.sys_stt_tx.lock().unwrap().is_some());
    }

    #[test]
    fn m3_system_only_loop_buffers_16k_sine_and_keeps_mic_closed() {
        use std::f64::consts::TAU;

        let clock = Arc::new(FakeUtcClock::new(10_000));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock.clone());
        meter.shared.sys.running.store(true, Ordering::Release);

        let (mut sys_prod, sys_cons) = audio_ring(48_000, 1);
        let shared_worker = Arc::clone(&meter.shared);
        let clock_worker: Arc<dyn Clock> = clock.clone();
        let handle = thread::spawn(move || {
            run_meter_loop(
                ActivityConfig::default(),
                clock_worker,
                Timestamp::from_millis(10_000),
                Some((sys_cons, 48_000)),
                None,
                false,
                shared_worker,
            );
        });

        // 300ms silence, 1.2s of 440 Hz at -6 dBFS peak, 300ms silence; 20ms per step.
        let mut tone_pos = 0usize;
        for step in 0..90 {
            let frame: Vec<i16> = if (15..75).contains(&step) {
                let f = (tone_pos..tone_pos + 960)
                    .map(|n| ((TAU * 440.0 * n as f64 / 48_000.0).sin() * 16_384.0) as i16)
                    .collect();
                tone_pos += 960;
                f
            } else {
                vec![0; 960]
            };
            clock.advance(20);
            sys_prod.push_interleaved(&frame);
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(40));
        assert!(!meter.is_running(CaptureSource::Microphone));

        meter.shared.stop_requested.store(true, Ordering::Release);
        let _ = handle.join();

        let pcm = meter.system_pcm_16k(
            Timestamp::from_millis(10_000),
            Timestamp::from_millis(12_000),
            8_000,
        );
        // 60 voiced chunks plus 2 silent chunks of margin on each side.
        assert_eq!(pcm.len(), 64 * 320);
        assert!(pcm[..640].iter().all(|&s| s == 0.0));
        assert!(pcm[pcm.len() - 640..].iter().all(|&s| s == 0.0));
        for (m, &s) in pcm[640..640 + 60 * 320].iter().enumerate() {
            let expected = 0.5 * (TAU * 440.0 * m as f64 / 16_000.0).sin();
            assert!(
                (f64::from(s) - expected).abs() < 1e-3,
                "sample {m}: {s} vs {expected}"
            );
        }
        assert!(!meter.is_running(CaptureSource::Microphone));
    }

    #[test]
    fn f3_xrun_flags_capture_lost_without_failing_stream() {
        let clock = Arc::new(FakeUtcClock::new(10_000));
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), clock);
        assert!(!meter.has_mic_capture_loss());

        // WASAPI discontinuity (Xrun) marks capture_lost for MicOnly without killing the stream.
        handle_stream_error(
            &meter.shared,
            CaptureSource::Microphone,
            cpal::Error::new(cpal::ErrorKind::Xrun),
        );
        assert!(meter.has_mic_capture_loss());
        assert!(!meter.shared.mic.failed.load(Ordering::Acquire));
        assert!(meter.take_failure().is_none());

        // Fatal device error marks failed and records pending failure.
        handle_stream_error(
            &meter.shared,
            CaptureSource::Microphone,
            cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable),
        );
        assert!(meter.shared.mic.failed.load(Ordering::Acquire));
        assert!(meter.take_failure().is_some());
    }
}
